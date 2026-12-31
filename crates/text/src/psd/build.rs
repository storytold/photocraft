use super::edit::{
    TEMPLATE_NODES, all_copies_fit, compact, copies_fit_plus, edited_object, fits, is_stub, names_one_frame, new_object, pad_frames, td_edited_object,
    with_modes,
};
use super::import::{
    DYNAMIC_LAYOUTS, DYNAMIC_POSITIONS, DYNAMIC_PREFIX, OPENTYPE_KEYS, TXT2_FEATURES, TXT2_STYLISTIC_SETS, TXT2_TSUME, dynamic_text, kern_units, manual,
    object_frame, pair_runs, parse_txt2, postscript_for, real,
};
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

pub(crate) fn style_sheet_data(s: &CharStyle, font: usize, k: f32) -> E {
    let (color_type, values) = fill_color(&s.color);
    let mut opentype: Vec<(String, E)> =
        OPENTYPE_KEYS.iter().filter(|(_, tag)| flag_feature(s, tag) == Some(true)).map(|(key, _)| (key.to_string(), E::Bool(true))).collect();
    let mut dict = vec![
        ("Font".into(), E::Int(font as i64)),
        ("FontSize".into(), real(s.size_pt / k)),
        ("FauxBold".into(), E::Bool(s.faux_bold)),
        ("FauxItalic".into(), E::Bool(s.faux_italic)),
        ("AutoLeading".into(), E::Bool(s.leading_pt.is_none())),
        ("Leading".into(), real(s.leading_pt.unwrap_or(0.0) / k)),
        ("HorizontalScale".into(), real(s.horizontal_scale)),
        ("VerticalScale".into(), real(s.vertical_scale)),
        ("Tracking".into(), E::Int(s.tracking.round() as i64)),
        ("Tsume".into(), real(s.tsume)),
        ("AutoKerning".into(), E::Bool(s.kerning != Kerning::Off)),
        ("Kerning".into(), E::Int(kern_units(s.kern))),
        ("BaselineShift".into(), real(s.baseline_shift_pt / k)),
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

pub(crate) fn paragraph_properties(p: &ParagraphStyle, k: f32) -> E {
    let j = match p.align {
        TextAlign::Left => 0,
        TextAlign::Right => 1,
        TextAlign::Center => 2,
        TextAlign::JustifyLeft => 3,
        TextAlign::JustifyRight => 4,
        TextAlign::JustifyCenter => 5,
        TextAlign::JustifyAll => 6,
    };
    let mut items = vec![
        ("Justification".into(), E::Int(j)),
        ("FirstLineIndent".into(), real(p.first_line_indent_pt / k)),
        ("StartIndent".into(), real(p.start_indent_pt / k)),
        ("EndIndent".into(), real(p.end_indent_pt / k)),
        ("SpaceBefore".into(), real(p.space_before_pt / k)),
        ("SpaceAfter".into(), real(p.space_after_pt / k)),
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
fn txt2_style_runs(
    layer: &TextLayer,
    base: &E,
    fonts: &mut Vec<E>,
    dpi: f32,
    seed_empty: bool,
    variation_axes: &mut impl FnMut(&CharStyle) -> Option<Vec<i64>>,
) -> Result<Option<Vec<E>>, Txt2Error> {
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
        let key = (postscript_for(s), variation_axes(s));
        let font = *looked_up.entry(key).or_insert_with_key(|(name, axes)| txt2_font(fonts, name, axes.as_deref(), seed_empty));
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
    /// A paragraph run of the block is too large to copy once for each paragraph whose hyphenation
    /// settings differ inside it, or the runs would be more than the import reads; one paragraph's
    /// settings written over the whole run would be read back for the others.
    ParagraphRunTooLarge,
}

impl std::fmt::Display for Txt2Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FillColourDropped => f.write_str("a text style's fill colour is too large to rewrite, so its style cannot be restyled"),
            Self::ParagraphRunTooLarge => f.write_str("the paragraph runs are too large or too many to split where the hyphenation settings change"),
        }
    }
}

impl std::error::Error for Txt2Error {}

/// Whether the style runs of a `Txt2` text model (`/6 /0`) agree with `layer`'s character runs
/// on every key [`txt2_style_runs`] writes, the auto-kern mode aside ([`with_modes`] refits that
/// on its own): font (by name, through `fonts`, the block's font list), size, faux bold and
/// italic, leading, scales, tracking, fill colour and the OpenType keys. A key the file's run
/// lacks, or holds as another type, is no evidence of an edit and is skipped, so an unedited
/// save still gets the file's block back byte for byte (#2374); a key that disagrees means the
/// layer's style was edited since the file was written (#8415). The one absence that counts is the
/// Contextual Alternates flag `/20` of a layer with it off: a run without it reads back as on.
fn txt2_style_matches(layer: &TextLayer, model: &E, fonts: &[E], dpi: f32, variation_axes: &mut impl FnMut(&CharStyle) -> Option<Vec<i64>>) -> bool {
    let Some(file_runs) = model.path(&["6", "0"]).and_then(E::as_array) else { return true };
    let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    style_runs_match(layer, file_runs, "1", &["0", "0", "6"], |s, style| txt2_style_agrees(s, style, fonts, k, variation_axes))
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
fn style_runs_match(layer: &TextLayer, file_runs: &[E], len_key: &str, style_path: &[&str], mut agrees: impl FnMut(&CharStyle, &E) -> bool) -> bool {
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
fn txt2_style_agrees(s: &CharStyle, style: &E, fonts: &[E], k: f32, variation_axes: &mut impl FnMut(&CharStyle) -> Option<Vec<i64>>) -> bool {
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(b.abs()).max(1.0);
    let number = |key: &str, want: f32| style.get(key).and_then(E::as_f64).is_none_or(|v| close(v, f64::from(want)));
    let flag = |key: &str, want: bool| style.get(key).and_then(E::as_bool).is_none_or(|v| v == want);
    let font_entry = style.get("0").and_then(E::as_i64).and_then(|i| usize::try_from(i).ok()).and_then(|i| fonts.get(i));
    if font_entry.and_then(|f| f.path(&["0", "0", "0"])).and_then(E::as_str).is_some_and(|name| name != postscript_for(s)) {
        return false;
    }
    if font_entry.and_then(txt2_entry_axes).as_deref() != variation_axes(s).as_deref() {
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

/// A `Txt2` font-list entry (`<< /0 << /99 /CoolTypeFont /0 << /0 name /2 type [/4 [ axes... ]] >> >> >>`).
fn txt2_font_entry(name: &str, kind: i64, axes: Option<&[i64]>) -> E {
    let mut ident = vec![("0".into(), E::String(name.to_string())), ("2".into(), E::Int(kind))];
    if let Some(axes) = axes {
        ident.push(("4".into(), E::Array(axes.iter().copied().map(E::Int).collect())));
    }
    E::Dict(vec![("0".into(), E::Dict(vec![("99".into(), E::Name("CoolTypeFont".into())), ("0".into(), E::Dict(ident))]))])
}

/// The 16.16 fixed-point variable-font axis values (`/0 /0 /4`) of a `Txt2` font-list entry.
pub(super) fn txt2_entry_axes(entry: &E) -> Option<Vec<i64>> {
    let arr = entry.path(&["0", "0", "4"]).and_then(E::as_array)?;
    (!arr.is_empty()).then(|| arr.iter().map(E::as_i64).collect()).flatten()
}

/// The index of the PostScript font `name` (with optional 16.16 fixed-point variable-font `axes`
/// in `/0 /0 /4`, #27527) in a `Txt2` font list (`<< /0 << /99 /CoolTypeFont /0 << /0 name /2 type
/// >> >> >>` entries), appending it (shaped like the list's first entry) when missing. Two custom
/// positions of the same font get separate entries. An empty list gets a seeded CoolTypeFont entry
/// only when `seed_empty` is set — a PhotoCraft-native block (#10308); a file's own block keeps
/// its `/0` as it was (#2374), so `None` there, as before.
fn txt2_font(fonts: &mut Vec<E>, name: &str, axes: Option<&[i64]>, seed_empty: bool) -> Option<i64> {
    let matches = |f: &E| f.path(&["0", "0", "0"]).and_then(E::as_str) == Some(name) && txt2_entry_axes(f).as_deref() == axes;
    if let Some(i) = fonts.iter().position(matches) {
        return i64::try_from(i).ok();
    }
    if fonts.is_empty() {
        if !seed_empty {
            return None;
        }
        fonts.push(txt2_font_entry(name, 0, axes));
        return Some(0);
    }
    let mut entry = fonts.first()?.clone();
    let font = entry.get_mut("0")?.get_mut("0")?;
    let kind = font.get("2").cloned();
    *font = E::Dict(vec![("0".into(), E::String(name.to_string()))]);
    if let Some(kind) = kind {
        font.set("2", kind);
    }
    if let Some(axes) = axes {
        font.set("4", E::Array(axes.iter().copied().map(E::Int).collect()));
    }
    fonts.push(entry);
    i64::try_from(fonts.len() - 1).ok()
}

/// The highest text-object number honoured here (`TextIndex`, and the slot array [`build_txt2`]
/// sizes). PSD text objects are numbered densely from 0; a crafted file can name object
/// `i32::MAX`, and sizing the array by it would make every save allocate gigabytes.
pub const MAX_TEXT_INDEX: i32 = 0xFFFF;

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
/// Optical — and so are Stylistic Sets and the other [`TXT2_FEATURES`] flags (#10308), custom
/// variable-font axis positions (#27527), and capitalized words kept whole (#29151). A fresh
/// document of ordinary Metrics text with none of those has nothing to put in the block.
/// Writing Photoshop's empty `<< /0 << >> >>` stub anyway makes some readers (Photopea)
/// fail (#3514); the export omits the block for such a document. Type on a path needs it too: its
/// path and range live only in the block's frame (see `psd_path`).
pub fn needs_txt2(objects: &[(i32, &TextLayer)]) -> bool {
    objects.iter().any(|(_, l)| {
        matches!(l.shape, TextShape::Path { .. })
            || l.paragraphs.iter().any(|p| !p.style.hyphenate_capitalized)
            || l.char_runs()
                .iter()
                .any(|r| r.style.kerning == Kerning::Optical || txt2_only_opentype(&r.style) || crate::fonts::has_custom_variations(&r.style))
    })
}

/// Whether reopening the older Photoshop's object `entry` alone gives `layer` back what only
/// `Txt2` holds (#23727): import reads no OpenType settings from these objects, and a character
/// without an `AutoKern` mode (its run has none, or the runs stop before it) reopens as EngineData
/// says (Metrics, or Off), never Optical.
fn td_reopens_txt2_only(layer: &TextLayer, entry: &E) -> bool {
    let runs = layer.char_runs();
    if runs.iter().any(|r| txt2_only_opentype(&r.style) || crate::fonts::has_custom_variations(&r.style))
        || layer.paragraphs.iter().any(|p| !p.style.hyphenate_capitalized)
    {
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
/// `layer`'s character style, when it no longer says them. Returns whether the entry changed,
/// and whether it now says everything about the layer (#23443): a mismatch it can't take, or a
/// `Txt2`-only setting it can't give back, needs the numbered objects.
fn td_refit_entry(entries: &mut [E], at: usize, layer: &TextLayer, text: &str, fonts: &mut Vec<E>, dpi: f32) -> (bool, bool) {
    let (mut changed, mut matches) = (false, true);
    // The entry's own text is the check, so a file a previous save left with a stale copy beside
    // a current `/1 /1` object is repaired here too.
    let stale = entries.get(at).is_some_and(|entry| entry.path(&["Model", "Text"]).and_then(E::as_str) != Some(text));
    let fixed = stale.then(|| entries.get(at).and_then(|entry| td_edited_object(entry, text))).flatten();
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
    if let Some(model) = entries.get_mut(at).and_then(|entry| entry.get_mut("Model")) {
        let spaced = super::spacing::set_older(model, layer);
        changed |= spaced.changed;
        matches &= spaced.complete;
    }
    if let Some(entry) = entries.get(at) {
        matches &= td_reopens_txt2_only(layer, entry);
    }
    (changed, matches)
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

/// A point-text object with a view naming frame `frame` and empty style runs, for a layer the
/// file's block has no object for and no template to copy (#10308, #7698). Style runs are filled
/// by [`txt2_style_runs`] next.
fn fresh_point_text_object(frame: usize, text: &str) -> E {
    let frame = i64::try_from(frame).unwrap_or(0);
    let view = E::Dict(vec![("0".into(), E::Array(vec![E::Dict(vec![("0".into(), E::Int(frame))])]))]);
    // One paragraph run per `\r`-terminated paragraph (lengths in UTF-16 code units), as
    // `edited_object` refits them. The reference refuses a run without properties (#29151).
    let model = E::Dict(vec![
        ("0".into(), E::String(text.to_string())),
        ("5".into(), E::Dict(vec![("0".into(), default_paragraph_runs(text))])),
        ("6".into(), E::Dict(vec![("0".into(), E::Array(vec![]))])),
    ]);
    E::Dict(vec![("0".into(), model), ("1".into(), view)])
}

/// The document's `Txt2` block for `objects`: `(TextIndex, layer)` pairs, one text object each
/// at the slot its `TextIndex` names (see [`set_text_index`] and [`text_index`]; unused slots are
/// empty dictionaries), carrying the automatic kerning mode of every pair (`/11`: 0 manual,
/// 1 metrics, 2 optical) — the one thing EngineData can't say (`AutoKerning true` covers Metrics
/// and Optical alike). PSD export writes this block for the type layers it writes `TySh` data
/// for; [`apply_txt2`] reads it back. Numbers outside `0..=`[`MAX_TEXT_INDEX`] are skipped: the
/// slot array is sized by real text objects, never by a file's numbers.
///
/// `previous` is the block this replaces (the file's own). A kept object — one whose text is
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
    // A refused restyle keeps the file's block, with the hyphenation settings and spacing brought up to date.
    build_txt2_at(objects, previous, 72.0).unwrap_or_else(|_| keep_txt2(objects, previous))
}

/// The block `previous` for a save that could not rewrite it ([`build_txt2_at`] refused): as it
/// was, but with the hyphenation settings (#29151), the spacing (#29156) and the tsume of `objects`, in the numbered objects
/// and (but for tsume) in the older Photoshop's (`/DocumentObjects /TextObjects`). The layers' own type data is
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
    let Some(previous) = previous else { return (Vec::new(), objects.iter().filter(|(_, l)| holds_capitalized_off(l)).count()) };
    let (block, refused) = refresh_txt2_paragraphs(objects, previous);
    (block.unwrap_or_else(|| previous.to_vec()), refused)
}

/// Whether `layer` keeps capitalized words whole off in some paragraph, a setting only the shared
/// text block holds.
fn holds_capitalized_off(layer: &TextLayer) -> bool {
    layer.paragraphs.iter().any(|p| !p.style.hyphenate_capitalized)
}

/// [`keep_txt2`]'s block, or `None` when it would be `previous` itself, with the number of layers
/// whose settings could not be written.
fn refresh_txt2_paragraphs(objects: &[(i32, &TextLayer)], previous: &[u8]) -> (Option<Vec<u8>>, usize) {
    let lost = || objects.iter().filter(|(_, l)| holds_capitalized_off(l)).count();
    let Some(mut block) = parse_txt2(previous) else { return (None, lost()) };
    let before = block.clone();
    refresh_older_spacing(&mut block, objects);
    let Some(E::Array(slots)) = block.get_mut("1").and_then(|o| o.get_mut("1")) else {
        // Only the older objects (if any) were brought up to date.
        return match block {
            _ if block == before => (None, lost()),
            E::Dict(items) => (Some(ed::write_bare(&items)), lost()),
            _ => (None, lost()),
        };
    };
    let mut refused = 0;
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
            object.set("0", model);
            if spaced.changed
                && let E::Dict(entries) = object
            {
                // Pen positions laid out with the old spacing no longer apply.
                entries.retain(|(key, _)| key != "21");
            }
        }
    }
    match block {
        _ if block == before => (None, refused),
        E::Dict(items) => (Some(ed::write_bare(&items)), refused),
        _ => (None, refused),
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

/// [`build_txt2`] for a document of `dpi` (the style runs of new and edited objects carry sizes
/// in the document's points, as EngineData does). An error when a restyle would lose a style's
/// fill colour ([`Txt2Error`]); nothing is written then.
pub fn build_txt2_at(objects: &[(i32, &TextLayer)], previous: Option<&[u8]>, dpi: f32) -> Result<Vec<u8>, Txt2Error> {
    build_txt2_counting(objects, previous, dpi).map(|(block, _)| block)
}

/// Looks up the 16.16 fixed-point variable-font axis array for `style` via [`crate::shared`],
/// avoiding the lock entirely when `style` sets no custom variations.
fn shared_variation_axes(style: &CharStyle) -> Option<Vec<i64>> {
    if !crate::fonts::has_custom_variations(style) {
        return None;
    }
    crate::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).fonts.txt2_variation_axes(style)
}

/// Ensures a legacy-only `Txt2` block promoted to numbered objects has the outer `/98` version
/// and `/0 /8 /0` frame list that frame-bearing numbered objects require.
fn ensure_numbered_containers(outer: &mut E) {
    if outer.get("98").is_none() {
        outer.set("98", E::Dict(vec![("0".into(), E::Int(14))]));
    }
    if !matches!(outer.get("0"), Some(E::Dict(_))) {
        outer.set("0", E::dict());
    }
    if let Some(doc @ E::Dict(_)) = outer.get_mut("0")
        && doc.path(&["8", "0"]).and_then(E::as_array).is_none()
    {
        doc.set("8", E::Dict(vec![("0".into(), E::Array(vec![]))]));
    }
}

/// Writes the numbered text-object `slots` into `outer`'s `/1 /1`, seeding document settings
/// `/1 /0` when `synthesize_numbered` is set.
fn write_numbered_slots(outer: &mut E, slots: Vec<E>, synthesize_numbered: bool) {
    match outer.get_mut("1") {
        Some(objs @ E::Dict(_)) => {
            if synthesize_numbered && objs.get("0").is_none() {
                objs.set("0", E::Dict(vec![("2".into(), E::Int(0))]));
            }
            objs.set("1", E::Array(slots));
        }
        _ if synthesize_numbered => outer.set("1", E::Dict(vec![("0".into(), E::Dict(vec![("2".into(), E::Int(0))])), ("1".into(), E::Array(slots))])),
        _ => outer.set("1", E::Dict(vec![("1".into(), E::Array(slots))])),
    }
}

/// [`build_txt2_at`], and the number of layers whose hyphenation settings the block could not take
/// ([`Txt2Error::ParagraphRunTooLarge`]): their objects are written without those settings, the
/// other layers' as usual, so one layer's refusal never costs another its object (Optical
/// kerning and the other settings only the block holds). The settings are then read from the
/// layer's own type data on reopen, but for capitalized words, which only the block can hold.
pub fn build_txt2_counting(objects: &[(i32, &TextLayer)], previous: Option<&[u8]>, dpi: f32) -> Result<(Vec<u8>, usize), Txt2Error> {
    build_txt2_counting_with(objects, previous, dpi, &mut shared_variation_axes)
}

fn build_txt2_counting_with(
    objects: &[(i32, &TextLayer)],
    previous: Option<&[u8]>,
    dpi: f32,
    variation_axes: &mut impl FnMut(&CharStyle) -> Option<Vec<i64>>,
) -> Result<(Vec<u8>, usize), Txt2Error> {
    let mut refused = 0usize;
    let prev = previous.and_then(parse_txt2);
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
    // A PhotoCraft-native block: the document had no `Txt2` of its own (#10308). Only such a
    // block — or a legacy-only Photoshop block (`DocumentObjects /TextObjects` without `/1 /1`)
    // that now carries custom variable-font axes (#27527) — gets fresh point-text objects,
    // minimal style runs, seeded font list, and frame list; other file blocks keep their own
    // structure (#2374, #7698).
    let native = prev.is_none();
    let legacy_only_prev = prev.as_ref().is_some_and(|p| p.path(&["1", "1"]).is_none()) && td.is_some();
    let any_custom_variations = objects.iter().any(|(_, l)| l.char_runs().iter().any(|r| crate::fonts::has_custom_variations(&r.style)));
    let synthesize_numbered = native || (legacy_only_prev && any_custom_variations);
    let seed_empty = synthesize_numbered;
    // Looked up once per save, not per layer: a crafted block with many objects must not cost
    // a pass over all of them for every type layer.
    let all_stubs = prev_objects.iter().all(is_stub);
    // A template is copied once per new layer, so a large one is skipped (the stub is written).
    let template = prev_objects.iter().rev().find(|o| names_one_frame(o) && fits(o, &mut { TEMPLATE_NODES }) && edited_object(o, "\r").is_some());
    // The frame each written object is drawn in, with its layer's shape (type on a path lives
    // only in the frame, #7962).
    let mut frame_shapes: Vec<(usize, usize, &TextShape)> = Vec::new();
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
        if let Some(entries) = td.as_mut() {
            let (changed, matches) = td_refit_entry(entries, at, layer, &text, &mut td_fonts, dpi);
            td_changed |= changed;
            td_all_match &= matches;
        }
        // A stub an earlier save wrote beside Photoshop's objects counts as no object at all, so
        // it is replaced like a missing one (below) and re-saving such a file repairs it, whether
        // or not the layer's text changed.
        let slot = prev_objects.get(at).filter(|o| !is_stub(o) || all_stubs);
        // Kept only while its style runs still say what the layer says (#8415): Photoshop reads
        // the character style from them, so a style-only edit (font, faux bold, size, …) must
        // restyle the object the way an edited one is, or the file's old style shows on reopen.
        let kept = slot.filter(|o| {
            let model = o.get("0");
            model.and_then(|m| m.get("0")).and_then(E::as_str) == Some(text.as_str())
                && model.is_some_and(|m| txt2_style_matches(layer, m, &fonts, dpi, variation_axes))
        });
        // An edited object (#6968): the file's object at this slot with its text changed. It keeps
        // the file's structure — paragraph runs, the view naming its frame, the rest — with every
        // run array refitted to the new text. A bare `<< /0 << /0 text /6 runs >> >>` stub in
        // Photoshop's block (no paragraph runs, no view) made Photoshop quit while opening the file.
        let edited = kept.is_none().then(|| slot.and_then(|o| edited_object(o, &text))).flatten();
        // A new object (#7698): a layer the file's block has no object for (a type layer added
        // here) takes the shape of one of the file's own objects, refitted the same way, with its
        // view naming its own frame. A bare stub beside Photoshop's objects, its slot without a
        // frame in `/0 /8 /0`, made Photoshop and Photopea refuse the file. A slot whose object
        // can't be refitted keeps the frame that object was drawn in.
        let fresh = (kept.is_none() && edited.is_none())
            .then(|| {
                // Without a template, only a PhotoCraft-native block (or a legacy-only block
                // promoted for custom variable-font axes) gets a fresh object; other file blocks
                // keep the stub they always got.
                if template.is_none() && !synthesize_numbered {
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
                // Prefer a file object as template (#7698); otherwise a point-text object with a
                // view naming its own frame so a PhotoCraft-native Txt2 still opens (#10308).
                let object = match template {
                    Some(template) => new_object(template, frame, &text)?,
                    None => fresh_point_text_object(frame, &text),
                };
                taken.insert(frame);
                frames_needed = frames_needed.max(frame.saturating_add(1));
                Some(object)
            })
            .flatten();
        let reuse = kept.is_some() || edited.is_some();
        let unchanged = kept.is_some();
        let mut object = kept.cloned().or(edited).or(fresh).unwrap_or_else(E::dict);
        let mut model = object.get("0").cloned().filter(|m| matches!(m, E::Dict(_))).unwrap_or_else(E::dict);
        // A new or edited object takes the layer's own style: Photoshop reads the character style
        // from these runs, so the template's (or the old text's) would show, and come back on
        // reopen. They are built on one of the object's own runs, every key Photoshop wrote kept;
        // without a template run, a minimal base is filled the same way (#10308).
        let styled = if unchanged {
            None
        } else {
            let file_base = (!is_stub(&object)).then(|| model.path(&["6", "0"]).and_then(E::as_array).and_then(<[E]>::first).cloned()).flatten();
            match file_base.or_else(|| synthesize_numbered.then(minimal_txt2_style_run)) {
                Some(base) => txt2_style_runs(layer, &base, &mut fonts, dpi, seed_empty, variation_axes)?,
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
                    if !unchanged {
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
        match model.get_mut("6") {
            Some(style_run @ E::Dict(_)) => style_run.set("0", E::Array(runs)),
            _ => model.set("6", E::Dict(vec![("0".into(), E::Array(runs))])),
        }
        object.set("0", model);
        if spaced.changed
            && let E::Dict(entries) = &mut object
        {
            // Pen positions laid out with the old spacing no longer apply.
            entries.retain(|(key, _)| key != "21");
        }
        if let Some(frame) = object_frame(&object, true) {
            frame_shapes.push((at, frame, &layer.shape));
        }
        if slots.len() <= at {
            slots.resize(at + 1, E::dict());
        }
        if let Some(slot) = slots.get_mut(at) {
            *slot = object;
        }
    }
    // The outer dictionary keeps whatever the block held (`/98` version, block extras, …), and
    // `/1` whatever it holds beside the text objects. A PhotoCraft-native block gets a frame list
    // (`/0 /8 /0`) so each object's view can name a frame (#10308, #7698); a file's block is never
    // given a `/0` or a frame list it didn't have (#2374).
    let mut outer = prev.clone().unwrap_or_else(|| {
        E::Dict(vec![
            ("98".into(), E::Dict(vec![("0".into(), E::Int(14))])),
            ("0".into(), E::Dict(vec![("8".into(), E::Dict(vec![("0".into(), E::Array(vec![]))]))])),
        ])
    });
    if synthesize_numbered && !native {
        ensure_numbered_containers(&mut outer);
    }
    pad_frames(&mut outer, slots.len().max(frames_needed));
    // A frame follows its layer's shape. Never rewrite a shared frame: unexported objects kept
    // from the input block can still use it.
    let mut claims: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for frame in slots.iter().filter_map(|object| object_frame(object, true)) {
        *claims.entry(frame).or_default() += 1;
    }
    if let Some(E::Array(frames)) = outer.get_mut("0").and_then(|v| v.get_mut("8")).and_then(|v| v.get_mut("0")) {
        for (slot, frame, shape) in frame_shapes {
            if claims.get(&frame) != Some(&1) {
                continue;
            }
            if let Some(entry) = frames.get_mut(frame) {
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
    if synthesize_numbered
        && let Some(doc @ E::Dict(_)) = outer.get_mut("0")
        && (native || doc.get("6").is_none())
    {
        doc.set("6", E::Dict(vec![("0".into(), E::Array(vec![native_paragraph_sheet()]))]));
    }
    // A file's block that holds only the older Photoshop's objects (no numbered `/1 /1`) gets no
    // numbered list while those objects still say everything about every layer (text, style and
    // auto-kern mode): an unedited save then writes the block back byte for byte (#23443). An
    // edit, or a layer with no older entry, still gets the numbered objects it always got.
    let older_only = !native && prev.as_ref().is_some_and(|p| p.path(&["1", "1"]).is_none()) && td.is_some() && all_in_td && td_all_match && !td_changed;
    if !older_only {
        write_numbered_slots(&mut outer, slots, synthesize_numbered);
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
        return Ok((bytes.to_vec(), refused));
    }
    let block = match outer {
        E::Dict(items) => ed::write_bare(&items),
        // Unreachable: `parse_txt2` and the fallback above both yield a dictionary.
        _ => ed::write_bare(&[]),
    };
    Ok((block, refused))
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
    let mut pruns = Vec::new();
    let mut plens = Vec::new();
    for (p, (old, n)) in paras.iter().zip(para_at) {
        // Composer, kinsoku and `LeadingType` aren't in the model:
        // the paragraph the text came from keeps them.
        let old = old.and_then(|i| old_props.get(i)).and_then(Option::as_ref);
        let mut props = paragraph_properties(&p.style, k);
        // `LeadingType` 0 is only our default for a paragraph that has none.
        if let (E::Dict(items), Some(_)) = (&mut props, old.and_then(|o| o.get("LeadingType"))) {
            items.retain(|(key, _)| key != "LeadingType");
        }
        let props = over(old, props, &[]);
        pruns.push(E::Dict(vec![("ParagraphSheet".into(), E::Dict(vec![("DefaultStyleSheet".into(), E::Int(0)), ("Properties".into(), props)]))]));
        plens.push(E::Int(n));
    }

    let Some(dict) = e.get_mut("EngineDict") else {
        return fresh();
    };
    let mut editor = dict.get("Editor").cloned().unwrap_or_else(E::dict);
    editor.set("Text", E::String(ed_text));
    dict.set("Editor", editor);
    let mut pr = dict.get("ParagraphRun").cloned().unwrap_or_else(E::dict);
    pr.set("RunArray", E::Array(pruns));
    pr.set("RunLengthArray", E::Array(plens));
    if pr.get("IsJoinable").is_none() {
        pr.set("IsJoinable", E::Int(1));
    }
    dict.set("ParagraphRun", pr);
    let mut sr = dict.get("StyleRun").cloned().unwrap_or_else(E::dict);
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
            let rd = e.get("ResourceDict").cloned().unwrap_or_else(E::dict);
            e.set(key, rd);
            continue;
        }
        let Some(rd) = e.get_mut(key) else { continue };
        let fontset = font_set(&fonts, rd.get("FontSet"));
        rd.set("FontSet", fontset);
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
        let out = txt2_style_runs(&layer, &base, &mut Vec::new(), 72.0, false, &mut |_| None).unwrap().expect("styled runs");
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
        assert_eq!(txt2_style_runs(&layer, &base, &mut Vec::new(), 72.0, false, &mut |_| None), Err(super::Txt2Error::FillColourDropped));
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

#[cfg(test)]
mod variable_font_txt2_tests {
    use super::{CharStyle, E, TextLayer, build_txt2, build_txt2_counting_with, needs_txt2, parse_txt2, txt2_entry_axes};
    use crate::fonts::{FontDb, INTER_REGULAR};
    use photocraft_doc::text::{FontVariation, TextRun};

    fn fixed_bytes(v: f32) -> [u8; 4] {
        ((v * 65536.0).round() as i32).to_be_bytes()
    }

    /// Rebuilds the bundled static font with a custom `name` and `fvar` table defining `axes`
    /// (`(tag, min, default, max)`) in exact `fvar` order and optional named `instances`
    /// (`(subfamily_name, ps_name, coords)`).
    fn synthetic_variable_font_with_instances(family: &str, ps_name: &str, axes: &[(&[u8; 4], f32, f32, f32)], instances: &[(&str, &str, &[f32])]) -> Vec<u8> {
        let source = INTER_REGULAR.as_slice();
        let mut names: Vec<(u16, String)> = vec![(1, family.into()), (2, "Regular".into()), (6, ps_name.into()), (16, family.into())];
        let mut next_id = 256u16;
        let axis_name_ids: Vec<u16> = axes
            .iter()
            .map(|(tag, ..)| {
                let id = next_id;
                next_id += 1;
                names.push((id, String::from_utf8_lossy(*tag).into_owned()));
                id
            })
            .collect();
        let inst_name_ids: Vec<(u16, u16)> = instances
            .iter()
            .map(|(subfamily, inst_ps, _)| {
                let sub_id = next_id;
                next_id += 1;
                let ps_id = next_id;
                next_id += 1;
                names.push((sub_id, (*subfamily).into()));
                names.push((ps_id, (*inst_ps).into()));
                (sub_id, ps_id)
            })
            .collect();
        let mut name = Vec::new();
        let mut strings = Vec::new();
        for value in [0u16, names.len() as u16, (6 + names.len() * 12) as u16] {
            name.extend(value.to_be_bytes());
        }
        for (id, value) in &names {
            let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for n in [3u16, 1, 0x409, *id, encoded.len() as u16, strings.len() as u16] {
                name.extend(n.to_be_bytes());
            }
            strings.extend(encoded);
        }
        name.extend(strings);

        let inst_size = (4 + axes.len() * 4 + usize::from(!instances.is_empty()) * 2) as u16;
        let mut fvar = Vec::new();
        for n in [1u16, 0, 16, 2, axes.len() as u16, 20, instances.len() as u16, inst_size] {
            fvar.extend(n.to_be_bytes());
        }
        for ((tag, min, default, max), name_id) in axes.iter().zip(axis_name_ids) {
            fvar.extend(*tag);
            for v in [*min, *default, *max] {
                fvar.extend(fixed_bytes(v));
            }
            fvar.extend([0, 0]);
            fvar.extend(name_id.to_be_bytes());
        }
        for ((_, _, coords), (sub_id, ps_id)) in instances.iter().zip(inst_name_ids) {
            fvar.extend(sub_id.to_be_bytes());
            fvar.extend([0, 0]);
            for &v in *coords {
                fvar.extend(fixed_bytes(v));
            }
            fvar.extend(ps_id.to_be_bytes());
        }

        let count = u16::from_be_bytes(source[4..6].try_into().unwrap()) as usize;
        let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
            .map(|i| {
                let r = 12 + i * 16;
                let at = u32::from_be_bytes(source[r + 8..r + 12].try_into().unwrap()) as usize;
                let len = u32::from_be_bytes(source[r + 12..r + 16].try_into().unwrap()) as usize;
                (source[r..r + 4].try_into().unwrap(), source[at..at + len].to_vec())
            })
            .filter(|(tag, _)| tag != b"name" && tag != b"fvar")
            .collect();
        tables.push((*b"name", name));
        if !axes.is_empty() {
            tables.push((*b"fvar", fvar));
        }
        tables.sort_by_key(|(tag, _)| *tag);

        let mut out = source[0..4].to_vec();
        for n in [tables.len() as u16, 0, 0, 0] {
            out.extend(n.to_be_bytes());
        }
        let mut at = 12 + 16 * tables.len();
        for (tag, data) in &tables {
            out.extend(tag);
            out.extend(0u32.to_be_bytes());
            out.extend((at as u32).to_be_bytes());
            out.extend((data.len() as u32).to_be_bytes());
            at += data.len().next_multiple_of(4);
        }
        for (_, data) in &tables {
            out.extend(data);
            out.resize(out.len().next_multiple_of(4), 0);
        }
        out
    }

    fn synthetic_variable_font(family: &str, ps_name: &str, axes: &[(&[u8; 4], f32, f32, f32)]) -> Vec<u8> {
        synthetic_variable_font_with_instances(family, ps_name, axes, &[])
    }

    fn layer_with(text: &str, style: CharStyle) -> TextLayer {
        TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() }
    }

    fn txt2_fonts(block: &E) -> &[E] {
        block.path(&["0", "1", "0"]).and_then(E::as_array).expect("Txt2 font list")
    }

    fn run_font_index(block: &E, slot: usize, run: usize) -> i64 {
        block
            .path(&["1", "1"])
            .and_then(E::as_array)
            .and_then(|slots| slots.get(slot))
            .and_then(|obj| obj.path(&["0", "6", "0"]))
            .and_then(E::as_array)
            .and_then(|runs| runs.get(run))
            .and_then(|r| r.path(&["0", "0", "6", "0"]))
            .and_then(E::as_i64)
            .expect("style run font index")
    }

    #[test]
    fn needs_txt2_for_custom_variable_font_axes() {
        let plain = layer_with("Hello", CharStyle { font_family: "Inter".into(), ..Default::default() });
        assert!(!needs_txt2(&[(0, &plain)]), "plain non-variable layer does not need Txt2");

        let custom = layer_with(
            "Hello",
            CharStyle {
                font_family: "VarTest".into(),
                variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }, FontVariation { axis: "wdth".into(), value: 75.0 }],
                ..Default::default()
            },
        );
        assert!(needs_txt2(&[(0, &custom)]), "custom variable font position must trigger Txt2");

        let invalid_only = layer_with(
            "Hello",
            CharStyle { font_family: "VarTest".into(), variations: vec![FontVariation { axis: "wght".into(), value: f32::NAN }], ..Default::default() },
        );
        assert!(!needs_txt2(&[(0, &invalid_only)]), "non-finite variation value does not trigger Txt2");
    }

    #[test]
    fn txt2_font_entry_writes_every_fvar_axis_in_font_order_including_defaults() {
        let mut db = FontDb::new();
        let bytes = synthetic_variable_font(
            "TriAxis Var",
            "TriAxisVar-Regular",
            &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0), (b"opsz", 8.0, 14.0, 72.0)],
        );
        db.register_font_data(bytes);

        // Pass axes in reverse order and omit opsz (default 14): /4 must follow fvar order [wght, wdth, opsz].
        let layer = layer_with(
            "Hello",
            CharStyle {
                font_family: "TriAxis Var".into(),
                postscript_name: Some("TriAxisVar_650.000wght_75.000wdth".into()),
                variations: vec![FontVariation { axis: "wdth".into(), value: 75.0 }, FontVariation { axis: "wght".into(), value: 650.0 }],
                ..Default::default()
            },
        );
        let (bytes, _) = build_txt2_counting_with(&[(0, &layer)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed = parse_txt2(&bytes).unwrap();
        let fonts = txt2_fonts(&parsed);
        assert_eq!(fonts.len(), 1);
        assert_eq!(fonts[0].path(&["0", "0", "0"]).and_then(E::as_str), Some("TriAxisVar_650.000wght_75.000wdth"));
        assert_eq!(txt2_entry_axes(&fonts[0]), Some(vec![42_598_400, 4_915_200, 917_504]));
    }

    #[test]
    fn two_custom_positions_of_same_font_get_separate_txt2_entries() {
        let mut db = FontDb::new();
        let bytes = synthetic_variable_font("DualAxis Var", "DualAxisVar-Regular", &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0)]);
        db.register_font_data(bytes);

        let a = CharStyle {
            font_family: "DualAxis Var".into(),
            postscript_name: Some("DualAxisVar_650.000wght_75.000wdth".into()),
            variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }, FontVariation { axis: "wdth".into(), value: 75.0 }],
            ..Default::default()
        };
        let b = CharStyle {
            font_family: "DualAxis Var".into(),
            postscript_name: Some("DualAxisVar_500.000wght_75.000wdth".into()),
            variations: vec![FontVariation { axis: "wght".into(), value: 500.0 }, FontVariation { axis: "wdth".into(), value: 75.0 }],
            ..Default::default()
        };
        let layer0 = layer_with("First", a.clone());
        let layer1 = layer_with("Second", b.clone());
        let (raw, _) = build_txt2_counting_with(&[(0, &layer0), (1, &layer1)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed = parse_txt2(&raw).unwrap();
        let fonts = txt2_fonts(&parsed);
        assert_eq!(fonts.len(), 2);
        assert_eq!(txt2_entry_axes(&fonts[0]), Some(vec![42_598_400, 4_915_200]));
        assert_eq!(txt2_entry_axes(&fonts[1]), Some(vec![32_768_000, 4_915_200]));
        assert_eq!(run_font_index(&parsed, 0, 0), 0);
        assert_eq!(run_font_index(&parsed, 1, 0), 1);

        // Even when two positions share the same PostScript name (without variation suffix), they
        // still get separate font entries with distinct /4 arrays.
        let same_ps_a = CharStyle { postscript_name: Some("DualAxisVar-Regular".into()), ..a };
        let same_ps_b = CharStyle { postscript_name: Some("DualAxisVar-Regular".into()), ..b };
        let mixed =
            TextLayer { text: "AB".into(), runs: vec![TextRun { len: 1, style: same_ps_a }, TextRun { len: 1, style: same_ps_b }], ..Default::default() };
        let (raw2, _) = build_txt2_counting_with(&[(0, &mixed)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed2 = parse_txt2(&raw2).unwrap();
        let fonts2 = txt2_fonts(&parsed2);
        assert_eq!(fonts2.len(), 2);
        assert_eq!(txt2_entry_axes(&fonts2[0]), Some(vec![42_598_400, 4_915_200]));
        assert_eq!(txt2_entry_axes(&fonts2[1]), Some(vec![32_768_000, 4_915_200]));
        assert_eq!(run_font_index(&parsed2, 0, 0), 0);
        assert_eq!(run_font_index(&parsed2, 0, 1), 1);
    }

    #[test]
    fn non_variable_fonts_do_not_get_axis_array() {
        let mut db = FontDb::new();
        let bytes = synthetic_variable_font("DualAxis Var", "DualAxisVar-Regular", &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0)]);
        db.register_font_data(bytes);

        let var_layer = layer_with(
            "Var",
            CharStyle {
                font_family: "DualAxis Var".into(),
                variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }, FontVariation { axis: "wdth".into(), value: 75.0 }],
                ..Default::default()
            },
        );
        let static_layer = layer_with("Plain", CharStyle { font_family: "Inter".into(), postscript_name: Some("Inter-Regular".into()), ..Default::default() });
        // Variable font first, static font second: cloning fonts[0] must not leak /4 onto Inter-Regular.
        let (raw, _) = build_txt2_counting_with(&[(0, &var_layer), (1, &static_layer)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed = parse_txt2(&raw).unwrap();
        let fonts = txt2_fonts(&parsed);
        assert_eq!(fonts.len(), 2);
        assert_eq!(txt2_entry_axes(&fonts[0]), Some(vec![42_598_400, 4_915_200]));
        assert_eq!(txt2_entry_axes(&fonts[1]), None);
    }

    #[test]
    fn unknown_font_with_custom_variations_falls_back_gracefully() {
        let layer = layer_with(
            "Fallback",
            CharStyle {
                font_family: "NotInstalledVarFont".into(),
                postscript_name: Some("NotInstalledVarFont_650.000wght_75.000wdth".into()),
                variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }, FontVariation { axis: "wdth".into(), value: 75.0 }],
                ..Default::default()
            },
        );
        let raw = build_txt2(&[(0, &layer)], None);
        let parsed = parse_txt2(&raw).unwrap();
        let fonts = txt2_fonts(&parsed);
        assert_eq!(fonts.len(), 1);
        assert_eq!(txt2_entry_axes(&fonts[0]), Some(vec![42_598_400, 4_915_200]));
    }

    #[test]
    fn roundtrip_and_style_edit_of_txt2_variation_axes() {
        let mut db = FontDb::new();
        let bytes = synthetic_variable_font("DualAxis Var", "DualAxisVar-Regular", &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0)]);
        db.register_font_data(bytes);

        let initial = layer_with(
            "Hello",
            CharStyle {
                font_family: "DualAxis Var".into(),
                postscript_name: Some("DualAxisVar-Regular".into()),
                variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }, FontVariation { axis: "wdth".into(), value: 75.0 }],
                ..Default::default()
            },
        );
        let (first, _) = build_txt2_counting_with(&[(0, &initial)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        // Unedited save returns exact same bytes.
        let (unedited, _) = build_txt2_counting_with(&[(0, &initial)], Some(&first), 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        assert_eq!(unedited, first);

        // Editing variation axes (keeping same text and PostScript name) must restyle and add a new font entry with updated /4.
        let edited = layer_with(
            "Hello",
            CharStyle {
                font_family: "DualAxis Var".into(),
                postscript_name: Some("DualAxisVar-Regular".into()),
                variations: vec![FontVariation { axis: "wght".into(), value: 500.0 }, FontVariation { axis: "wdth".into(), value: 75.0 }],
                ..Default::default()
            },
        );
        let (updated, _) = build_txt2_counting_with(&[(0, &edited)], Some(&first), 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed = parse_txt2(&updated).unwrap();
        let fonts = txt2_fonts(&parsed);
        assert_eq!(fonts.len(), 2);
        assert_eq!(run_font_index(&parsed, 0, 0), 1);
        assert_eq!(txt2_entry_axes(&fonts[1]), Some(vec![32_768_000, 4_915_200]));
    }

    #[test]
    fn static_font_with_leftover_variation_does_not_get_axis_array() {
        let mut db = FontDb::new();
        let layer = layer_with(
            "Static",
            CharStyle {
                font_family: "Inter".into(),
                postscript_name: Some("Inter-Regular".into()),
                variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }],
                ..Default::default()
            },
        );
        let (raw, _) = build_txt2_counting_with(&[(0, &layer)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed = parse_txt2(&raw).unwrap();
        let fonts = txt2_fonts(&parsed);
        assert_eq!(fonts.len(), 1);
        assert_eq!(fonts[0].path(&["0", "0", "0"]).and_then(E::as_str), Some("Inter-Regular"));
        assert_eq!(txt2_entry_axes(&fonts[0]), None);
    }

    #[test]
    fn named_instance_coordinates_preserved_when_style_omits_axis() {
        let mut db = FontDb::new();
        let bytes = synthetic_variable_font_with_instances(
            "Inst Var",
            "InstVar-Regular",
            &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0)],
            &[("Condensed", "InstVar-Condensed", &[400.0, 75.0]), ("Bold Condensed", "InstVar-BoldCondensed", &[700.0, 75.0])],
        );
        db.register_font_data(bytes);

        // Style names the width-75 instance and overrides only wght: wdth must stay 75, not fvar default 100.
        let layer = layer_with(
            "Hello",
            CharStyle {
                font_family: "Inst Var".into(),
                postscript_name: Some("InstVar-Condensed".into()),
                variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }],
                ..Default::default()
            },
        );
        let (raw, _) = build_txt2_counting_with(&[(0, &layer)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed = parse_txt2(&raw).unwrap();
        assert_eq!(txt2_entry_axes(&txt2_fonts(&parsed)[0]), Some(vec![42_598_400, 4_915_200]));

        // Style names BoldCondensed (wght=700, wdth=75) and overrides only wdth: wght must come from
        // the named instance (700), not style.weight (500) or fvar default (400).
        let layer2 = layer_with(
            "World",
            CharStyle {
                font_family: "Inst Var".into(),
                postscript_name: Some("InstVar-BoldCondensed".into()),
                weight: 500,
                variations: vec![FontVariation { axis: "wdth".into(), value: 80.0 }],
                ..Default::default()
            },
        );
        let (raw2, _) = build_txt2_counting_with(&[(0, &layer2)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed2 = parse_txt2(&raw2).unwrap();
        assert_eq!(txt2_entry_axes(&txt2_fonts(&parsed2)[0]), Some(vec![45_875_200, 5_242_880]));
    }

    #[test]
    fn mismatched_family_and_postscript_name_uses_postscript_face_axes() {
        let mut db = FontDb::new();
        db.register_font_data(synthetic_variable_font("DualAxis Var", "DualAxisVar-Regular", &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0)]));
        db.register_font_data(synthetic_variable_font(
            "TriAxis Var",
            "TriAxisVar-Regular",
            &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0), (b"opsz", 8.0, 14.0, 72.0)],
        ));

        let layer = layer_with(
            "Hello",
            CharStyle {
                font_family: "DualAxis Var".into(),
                postscript_name: Some("TriAxisVar-Regular".into()),
                variations: vec![
                    FontVariation { axis: "wght".into(), value: 650.0 },
                    FontVariation { axis: "wdth".into(), value: 75.0 },
                    FontVariation { axis: "opsz".into(), value: 24.0 },
                ],
                ..Default::default()
            },
        );
        let (raw, _) = build_txt2_counting_with(&[(0, &layer)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed = parse_txt2(&raw).unwrap();
        let fonts = txt2_fonts(&parsed);
        assert_eq!(fonts.len(), 1);
        assert_eq!(fonts[0].path(&["0", "0", "0"]).and_then(E::as_str), Some("TriAxisVar-Regular"));
        assert_eq!(txt2_entry_axes(&fonts[0]), Some(vec![42_598_400, 4_915_200, 1_572_864]));
    }

    #[test]
    fn imported_axes_survive_text_and_size_edits_and_clear_on_explicit_removal() {
        let mut db = FontDb::new();
        db.register_font_data(synthetic_variable_font("DualAxis Var", "DualAxisVar-Regular", &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0)]));

        let orig_installed = layer_with(
            "Hello",
            CharStyle {
                font_family: "DualAxis Var".into(),
                postscript_name: Some("DualAxisVar-Regular".into()),
                size_pt: 24.0,
                variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }, FontVariation { axis: "wdth".into(), value: 75.0 }],
                ..Default::default()
            },
        );
        let orig_uninstalled = layer_with(
            "World",
            CharStyle {
                font_family: "Missing Var".into(),
                postscript_name: Some("MissingVar-Regular".into()),
                size_pt: 24.0,
                variations: vec![FontVariation { axis: "wght".into(), value: 550.0 }, FontVariation { axis: "wdth".into(), value: 85.0 }],
                ..Default::default()
            },
        );
        let tysh0 = crate::psd::set_text_index(&crate::psd::build_tysh(&orig_installed, 72.0, None).unwrap(), 0).unwrap();
        let tysh1 = crate::psd::set_text_index(&crate::psd::build_tysh(&orig_uninstalled, 72.0, None).unwrap(), 1).unwrap();
        let (exported, _) = build_txt2_counting_with(&[(0, &orig_installed), (1, &orig_uninstalled)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let exported_tree = parse_txt2(&exported).unwrap();

        // Import both layers back from TySh + Txt2.
        let mut re0 = crate::psd::text_layer_from_tysh(&tysh0, 72.0).unwrap();
        let mut re1 = crate::psd::text_layer_from_tysh(&tysh1, 72.0).unwrap();
        crate::psd::import::apply_txt2_with(&mut re0, &tysh0, &exported_tree, &mut |s, raw| db.decode_txt2_variation_axes(s, raw));
        crate::psd::import::apply_txt2_with(&mut re1, &tysh1, &exported_tree, &mut |s, raw| db.decode_txt2_variation_axes(s, raw));

        // Installed font restores tagged variations; uninstalled font preserves raw /4 coordinates.
        assert_eq!(re0.runs[0].style.variations.len(), 2);
        assert!(re0.runs[0].style.psd_variation_axes.is_empty());
        assert!(re1.runs[0].style.variations.is_empty());
        assert_eq!(re1.runs[0].style.psd_variation_axes, vec![36_044_800, 5_570_560]);

        // Untouched save returns exact same bytes.
        let (untouched, _) = build_txt2_counting_with(&[(0, &re0), (1, &re1)], Some(&exported), 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        assert_eq!(untouched, exported);

        // Text and size edits on both installed and uninstalled layers preserve their imported /4 axes.
        let mut edited0 = re0.clone();
        edited0.text = "Hello!".into();
        edited0.runs[0].len = edited0.text.len();
        edited0.runs[0].style.size_pt = 36.0;
        let mut edited1 = re1.clone();
        edited1.text = "World!".into();
        edited1.runs[0].len = edited1.text.len();
        edited1.runs[0].style.size_pt = 36.0;
        let (after_edit, _) = build_txt2_counting_with(&[(0, &edited0), (1, &edited1)], Some(&exported), 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let after_edit_tree = parse_txt2(&after_edit).unwrap();
        let edit_fonts = txt2_fonts(&after_edit_tree);
        assert_eq!(txt2_entry_axes(&edit_fonts[run_font_index(&after_edit_tree, 0, 0) as usize]), Some(vec![42_598_400, 4_915_200]));
        assert_eq!(txt2_entry_axes(&edit_fonts[run_font_index(&after_edit_tree, 1, 0) as usize]), Some(vec![36_044_800, 5_570_560]));

        // Explicitly removing all custom axes from an imported layer rebuilds the object without /4.
        let mut cleared0 = re0.clone();
        cleared0.runs[0].style.variations.clear();
        let mut cleared1 = re1.clone();
        cleared1.runs[0].style.psd_variation_axes.clear();
        let (after_clear, _) = build_txt2_counting_with(&[(0, &cleared0), (1, &cleared1)], Some(&exported), 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let after_clear_tree = parse_txt2(&after_clear).unwrap();
        let clear_fonts = txt2_fonts(&after_clear_tree);
        assert_eq!(txt2_entry_axes(&clear_fonts[run_font_index(&after_clear_tree, 0, 0) as usize]), None);
        assert_eq!(txt2_entry_axes(&clear_fonts[run_font_index(&after_clear_tree, 1, 0) as usize]), None);
    }

    #[test]
    fn weight_400_and_implicit_italic_slant_match_rendering() {
        let mut db = FontDb::new();
        // Face whose fvar wght default is 300 (not 400) and has a negative slnt axis (no ital axis).
        db.register_font_data(synthetic_variable_font(
            "Slant Var",
            "SlantVar-Regular",
            &[(b"wght", 100.0, 300.0, 900.0), (b"wdth", 75.0, 100.0, 125.0), (b"slnt", -12.0, 0.0, 0.0)],
        ));

        let layer = layer_with(
            "Italic",
            CharStyle {
                font_family: "Slant Var".into(),
                postscript_name: Some("SlantVar-Regular".into()),
                weight: 400,
                italic: true,
                variations: vec![FontVariation { axis: "wdth".into(), value: 85.0 }],
                ..Default::default()
            },
        );
        let (raw, _) = build_txt2_counting_with(&[(0, &layer)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed = parse_txt2(&raw).unwrap();
        // wght=400 (from style.weight, not fvar default 300), wdth=85, slnt=-12 (clamped from -14).
        assert_eq!(txt2_entry_axes(&txt2_fonts(&parsed)[0]), Some(vec![26_214_400, 5_570_560, -786_432]));
    }

    #[test]
    fn mixed_family_named_static_face_emits_no_axes_unless_promoted() {
        let mut db = FontDb::new();
        // Mixed family: one static Regular face + one variable sibling.
        db.register_font_data(synthetic_variable_font("MixFam", "MixFam-Regular", &[]));
        db.register_font_data(synthetic_variable_font("MixFam", "MixFam-Variable", &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0)]));

        // Named static face with only `wdth=75` (no `wght`): layout keeps the static face,
        // so export must emit no `/4` axis array under `MixFam-Regular`.
        let static_style = CharStyle {
            font_family: "MixFam".into(),
            postscript_name: Some("MixFam-Regular".into()),
            weight: 400,
            variations: vec![FontVariation { axis: "wdth".into(), value: 75.0 }],
            ..Default::default()
        };
        assert_eq!(db.txt2_variation_axes(&static_style), None);

        // Named static face with explicit `wght=650`: layout promotes to the variable sibling,
        // so export emits the variable sibling's axes and TySh + Txt2 round-trip restores them.
        let promoted_style = CharStyle {
            font_family: "MixFam".into(),
            postscript_name: Some("MixFam-Regular".into()),
            weight: 400,
            variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }, FontVariation { axis: "wdth".into(), value: 75.0 }],
            ..Default::default()
        };
        assert_eq!(db.txt2_variation_axes(&promoted_style), Some(vec![42_598_400, 4_915_200]));

        let promoted_layer = layer_with("Promoted", promoted_style);
        let tysh = crate::psd::set_text_index(&crate::psd::build_tysh(&promoted_layer, 72.0, None).unwrap(), 0).unwrap();
        let (exported, _) = build_txt2_counting_with(&[(0, &promoted_layer)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed = parse_txt2(&exported).unwrap();
        let mut reopened = crate::psd::text_layer_from_tysh(&tysh, 72.0).unwrap();
        crate::psd::import::apply_txt2_with(&mut reopened, &tysh, &parsed, &mut |s, raw| db.decode_txt2_variation_axes(s, raw));
        assert!(reopened.runs[0].style.psd_variation_axes.is_empty());
        assert_eq!(reopened.runs[0].style.variations.len(), 2);
        assert_eq!(reopened.runs[0].style.variations[0].axis, "wght");
        assert!((reopened.runs[0].style.variations[0].value - 650.0).abs() < 1e-3);
        assert_eq!(reopened.runs[0].style.variations[1].axis, "wdth");
        assert!((reopened.runs[0].style.variations[1].value - 75.0).abs() < 1e-3);
    }

    #[test]
    fn legacy_only_psd_with_custom_variations_writes_framed_numbered_object_with_axes() {
        let mut db = FontDb::new();
        db.register_font_data(synthetic_variable_font("Legacy Var", "LegacyVar-Regular", &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0)]));

        // Build a minimal legacy-only Txt2 block (`DocumentObjects /TextObjects`, no `/1 /1`).
        let legacy_run = E::Dict(vec![
            ("Length".into(), E::Int(6)),
            (
                "RunData".into(),
                E::Dict(vec![(
                    "StyleSheet".into(),
                    E::Dict(vec![(
                        "Features".into(),
                        E::Dict(vec![("Font".into(), E::Int(0)), ("FontSize".into(), E::Real(24.0)), ("AutoKern".into(), E::Int(1))]),
                    )]),
                )]),
            ),
        ]);
        let legacy_obj = E::Dict(vec![(
            "Model".into(),
            E::Dict(vec![("Text".into(), E::String("Hello\r".into())), ("StyleRun".into(), E::Dict(vec![("RunArray".into(), E::Array(vec![legacy_run]))]))]),
        )]);
        let legacy_font = E::Dict(vec![("Name".into(), E::String("LegacyVar-Regular".into()))]);
        let legacy_bytes = crate::engine_data::write_bare(&[
            ("DocumentObjects".into(), E::Dict(vec![("TextObjects".into(), E::Array(vec![legacy_obj]))])),
            ("DocumentResources".into(), E::Dict(vec![("FontSet".into(), E::Dict(vec![("Resources".into(), E::Array(vec![legacy_font]))]))])),
        ]);

        let layer = layer_with(
            "Hello",
            CharStyle {
                font_family: "Legacy Var".into(),
                postscript_name: Some("LegacyVar-Regular".into()),
                size_pt: 24.0,
                variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }, FontVariation { axis: "wdth".into(), value: 85.0 }],
                ..Default::default()
            },
        );
        let (exported, _) = build_txt2_counting_with(&[(0, &layer)], Some(&legacy_bytes), 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let parsed = parse_txt2(&exported).unwrap();

        // Must write a frame-bearing numbered object, not an unframed stub.
        let obj = parsed.path(&["1", "1"]).and_then(E::as_array).and_then(|a| a.first()).expect("numbered object");
        assert!(!super::is_stub(obj), "legacy-only PSD with custom variations must not write an unframed stub");
        assert_eq!(obj.path(&["1", "0"]).and_then(E::as_array).and_then(|a| a.first()).and_then(|f| f.get("0")).and_then(E::as_i64), Some(0));
        assert!(parsed.path(&["0", "8", "0"]).and_then(E::as_array).is_some_and(|frames| !frames.is_empty()));
        assert!(parsed.path(&["0", "6", "0"]).and_then(E::as_array).is_some_and(|sheets| !sheets.is_empty()));
        assert!(parsed.path(&["1", "0"]).is_some());

        // Font entry carries `/4` in fvar order (wght=650, wdth=85).
        let fonts = txt2_fonts(&parsed);
        let fi = run_font_index(&parsed, 0, 0) as usize;
        assert_eq!(fonts[fi].path(&["0", "0", "0"]).and_then(E::as_str), Some("LegacyVar-Regular"));
        assert_eq!(txt2_entry_axes(&fonts[fi]), Some(vec![42_598_400, 5_570_560]));

        // Re-importing from TySh + exported Txt2 restores the variations.
        let tysh = crate::psd::set_text_index(&crate::psd::build_tysh(&layer, 72.0, None).unwrap(), 0).unwrap();
        let mut reopened = crate::psd::text_layer_from_tysh(&tysh, 72.0).unwrap();
        crate::psd::import::apply_txt2_with(&mut reopened, &tysh, &parsed, &mut |s, raw| db.decode_txt2_variation_axes(s, raw));
        assert_eq!(reopened.runs[0].style.variations.len(), 2);
        assert!((reopened.runs[0].style.variations[0].value - 650.0).abs() < 1e-3);
        assert!((reopened.runs[0].style.variations[1].value - 85.0).abs() < 1e-3);
    }

    #[test]
    fn mismatched_txt2_font_name_ignores_txt2_axes() {
        let mut db = FontDb::new();
        db.register_font_data(synthetic_variable_font("Other Var", "OtherVar-Regular", &[(b"wght", 100.0, 400.0, 900.0), (b"wdth", 75.0, 100.0, 125.0)]));

        // Export Txt2 under OtherVar-Regular with custom axes.
        let txt2_layer = layer_with(
            "Hello",
            CharStyle {
                font_family: "Other Var".into(),
                postscript_name: Some("OtherVar-Regular".into()),
                size_pt: 24.0,
                variations: vec![FontVariation { axis: "wght".into(), value: 650.0 }, FontVariation { axis: "wdth".into(), value: 85.0 }],
                ..Default::default()
            },
        );
        let (exported, _) = build_txt2_counting_with(&[(0, &txt2_layer)], None, 72.0, &mut |s| db.txt2_variation_axes(s)).unwrap();
        let exported_tree = parse_txt2(&exported).unwrap();

        // TySh names a different face (`TyShFont-Regular`).
        let tysh_layer = layer_with(
            "Hello",
            CharStyle { font_family: "TySh Font".into(), postscript_name: Some("TyShFont-Regular".into()), size_pt: 24.0, ..Default::default() },
        );
        let tysh = crate::psd::set_text_index(&crate::psd::build_tysh(&tysh_layer, 72.0, None).unwrap(), 0).unwrap();
        let mut reopened = crate::psd::text_layer_from_tysh(&tysh, 72.0).unwrap();
        crate::psd::import::apply_txt2_with(&mut reopened, &tysh, &exported_tree, &mut |s, raw| db.decode_txt2_variation_axes(s, raw));

        // Mismatched Txt2 axes must not be decoded onto or preserved under TyShFont-Regular.
        assert_eq!(reopened.runs[0].style.postscript_name.as_deref(), Some("TyShFont-Regular"));
        assert!(reopened.runs[0].style.variations.is_empty());
        assert!(reopened.runs[0].style.psd_variation_axes.is_empty());
    }
}
