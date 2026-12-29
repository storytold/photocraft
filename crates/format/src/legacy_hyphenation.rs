//! The hyphenation limits of a type layer in a document saved before paragraphs kept them
//! (#29151). Such a layer loads with the limits' defaults, while its kept type data (`psd_raw`)
//! and the document's kept `Txt2` block hold the real ones; an unedited PSD export compares the
//! layer with that block and would take the defaults for an edit and write them over the file's.
//! The readers follow the PSD import in `photocraft-text` (`para_style`, `apply_txt2_hyphenation`),
//! for the limits only.
//!
//! The same holds for the word spacing, letter spacing and glyph scaling of its paragraphs (#29156):
//! the file's real ranges are in the kept type data (`WordSpacing`, `LetterSpacing`, `GlyphSpacing`) and
//! the block (`/17` to `/19`), and the export would write the defaults over them.
//!
//! Hanging punctuation (#31472) came later and has its own marker: a layer without it loads with
//! the setting off, and an edit would write that over the file's. It is read from the type data
//! alone, as the import does.

use craft_psd::descriptor::Value as D;
use craft_psd::engine_data::{self as ed, Value as E};
use craft_psd::text::envelope::parse_tysh;
use photocraft_doc::TextLayer;
use photocraft_doc::text::{ParagraphRun, ParagraphStyle, SpacingRange};

/// The most runs read from a file's run arrays.
const MAX_RUNS: usize = 65_536;

/// The `Txt2` block `data` (a bare sequence of `/key value` pairs) parsed.
pub(crate) fn parse_txt2(data: &[u8]) -> Option<E> {
    let mut wrapped = Vec::with_capacity(data.len() + 4);
    wrapped.extend_from_slice(b"<<");
    wrapped.extend_from_slice(data);
    wrapped.extend_from_slice(b">>");
    ed::parse(&wrapped).ok().filter(|v| matches!(v, E::Dict(_)))
}

/// What a saved type layer's paragraphs lack, because the document it was saved in did not keep it yet.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Missing {
    /// The hyphenation limits (#29151).
    pub limits: bool,
    /// The word spacing, letter spacing and glyph scaling (#29156).
    pub spacing: bool,
    /// Hanging punctuation (#31472).
    pub hanging: bool,
}

/// Gives `layer` the `missing` settings: hanging punctuation from its `psd_raw`, the limits and the spacing ranges
/// from its `psd_raw` and `txt2`, as far as those still describe its text. The Hyphenate switch the layer has
/// stays. A layer without paragraphs (the default paragraph) is given them when one is not the default.
pub(crate) fn restore(layer: &mut TextLayer, txt2: Option<&E>, missing: Missing) {
    let Some(raw) = layer.psd_raw.clone() else { return };
    let Some(tysh) = parse_tysh(&raw) else { return };
    let was_empty = layer.paragraphs.is_empty();
    if was_empty {
        layer.paragraphs = layer.paragraph_runs();
    }
    if let Some(D::RawData(data)) = tysh.text.get("EngineData")
        && let Ok(engine) = ed::parse(data)
    {
        let txt = match tysh.text.get("Txt ") {
            Some(D::Text(s)) => Some(s.to_string_lossy().trim_end_matches('\0').to_string()),
            _ => None,
        };
        if missing.limits {
            engine_limits(layer, &engine, txt.as_deref());
        }
        if missing.spacing {
            engine_spacing(layer, &engine, txt.as_deref());
        }
        if missing.hanging {
            let hanging = |look: Look| look("Hanging").and_then(E::as_bool).unwrap_or(false);
            engine_values(layer, &engine, txt.as_deref(), hanging, |style, on| style.hanging_punctuation = *on);
        }
    }
    if (missing.limits || missing.spacing)
        && let Some(txt2) = txt2
        && let Some((text, runs)) = txt2_paragraph_runs(&tysh, txt2)
    {
        let own_text = |t: &str| t.strip_suffix('\r').unwrap_or(t).replace('\r', "\n") == layer.text;
        if own_text(text) {
            if missing.limits {
                txt2_limits(layer, text, runs);
            }
            if missing.spacing {
                txt2_spacing(layer, text, runs);
            }
        } else if missing.limits {
            // A text edit of a release from before the limits left the file's own text in this
            // block, so its paragraphs cannot be matched to the layer's. Capitalized words are in
            // no other place: when every paragraph says the same, the whole layer takes it.
            txt2_capitalized(layer, runs);
        }
    }
    if was_empty && layer.paragraphs.iter().all(|r| r.style == ParagraphStyle::default()) {
        layer.paragraphs.clear();
    }
}

fn count(v: &E) -> Option<u32> {
    v.as_i64().and_then(|n| u32::try_from(n).ok()).map(|n| n.min(1000))
}

fn zone(v: &E) -> Option<f32> {
    v.as_f64().map(|z| z as f32).filter(|z| z.is_finite() && *z >= 0.0)
}

/// The limits of a paragraph, in the order of [`ParagraphStyle`]'s fields.
type Limits = (u32, u32, u32, u32, f32);

fn set_limits(style: &mut ParagraphStyle, l: &Limits) {
    (style.hyphenate_word_size, style.hyphenate_after_first, style.hyphenate_before_last, style.hyphenate_limit, style.hyphenation_zone) = *l;
}

/// UTF-16 lengths over `text` as UTF-8 byte lengths, stopping once `text` is used up.
fn byte_lengths(text: &str, lens: &[f64]) -> Vec<usize> {
    let mut out = Vec::with_capacity(lens.len().min(text.len().saturating_add(1)));
    let mut chars = text.chars().peekable();
    let mut exhausted = false;
    for &l in lens.iter().take(MAX_RUNS) {
        if exhausted {
            break;
        }
        let mut units = l.max(0.0) as usize;
        let mut bytes = 0;
        while units > 0 {
            match chars.next() {
                Some(c) => {
                    units = units.saturating_sub(c.len_utf16());
                    bytes += c.len_utf8();
                }
                None => {
                    exhausted = true;
                    break;
                }
            }
        }
        if chars.peek().is_none() {
            exhausted = true;
        }
        out.push(bytes);
    }
    out
}

/// Reads a key of a paragraph run, resolved through its sheets.
type Look<'l, 'a> = &'l dyn Fn(&str) -> Option<&'a E>;

/// The limits of `engine`'s paragraph runs over the layer's paragraphs ([`engine_values`]).
fn engine_limits(layer: &mut TextLayer, engine: &E, txt: Option<&str>) {
    let default = ParagraphStyle::default();
    let read = |look: Look| -> Limits {
        let n = |key: &str, d: u32| look(key).and_then(count).unwrap_or(d);
        (
            n("HyphenatedWordSize", default.hyphenate_word_size),
            n("PreHyphen", default.hyphenate_after_first),
            n("PostHyphen", default.hyphenate_before_last),
            n("ConsecutiveHyphens", default.hyphenate_limit),
            look("Zone").and_then(zone).unwrap_or(default.hyphenation_zone),
        )
    };
    engine_values(layer, engine, txt, read, set_limits);
}

/// What `read` finds in `engine`'s paragraph runs, resolved through the paragraph sheets as the import
/// does (the run's own properties, its named sheet, the normal sheet), given to the layer's
/// paragraphs with `apply`. After a text edit the type data gives one value for every paragraph, when all of
/// its paragraphs have the same.
fn engine_values<'a, T: PartialEq>(
    layer: &mut TextLayer,
    engine: &'a E,
    txt: Option<&str>,
    read: impl Fn(Look<'_, 'a>) -> T,
    apply: impl Fn(&mut ParagraphStyle, &T),
) {
    let ed_text = engine.path(&["EngineDict", "Editor", "Text"]).and_then(E::as_str).unwrap_or("");
    let text = txt.unwrap_or_else(|| ed_text.strip_suffix('\r').unwrap_or(ed_text)).replace('\r', "\n");
    let res = engine.get("ResourceDict").or_else(|| engine.get("DocumentResources"));
    let para_set: &[E] = res.and_then(|r| r.get("ParagraphSheetSet")).and_then(E::as_array).unwrap_or(&[]);
    let normal = res
        .and_then(|r| r.get("TheNormalParagraphSheet"))
        .and_then(E::as_i64)
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| para_set.get(i))
        .or(para_set.first());
    let named = |sheet: &E| -> Option<&E> {
        if let Some(i) = sheet.get("Parent").and_then(E::as_i64).and_then(|i| usize::try_from(i).ok()).filter(|i| *i < para_set.len()) {
            return para_set.get(i);
        }
        let name = sheet.get("Name").and_then(E::as_str)?;
        para_set.iter().find(|s| s.get("Name").and_then(E::as_str) == Some(name))
    };
    let prun = engine.path(&["EngineDict", "ParagraphRun"]);
    let lens16: Vec<f64> =
        prun.and_then(|r| r.get("RunLengthArray")).and_then(E::as_array).map(|a| a.iter().take(MAX_RUNS).filter_map(E::as_f64).collect()).unwrap_or_default();
    let lens = byte_lengths(ed_text, &lens16);
    let sheets: Vec<&E> = prun
        .and_then(|r| r.get("RunArray"))
        .and_then(E::as_array)
        .map(|a| a.iter().filter_map(|x| x.get("ParagraphSheet")).take(lens.len().max(1)).collect())
        .unwrap_or_default();
    let found: Vec<(usize, T)> = sheets
        .iter()
        .zip(lens)
        .map(|(sheet, len)| {
            let props = [Some(*sheet), named(sheet), normal].map(|s| s.and_then(|s| s.get("Properties")));
            (len, read(&|key| props.into_iter().flatten().find_map(|p| p.get(key))))
        })
        .collect();
    let Some((_, first)) = found.first() else { return };
    let segs: Vec<(usize, Option<&T>)> = if text == layer.text {
        found.iter().map(|(len, v)| (*len, Some(v))).collect()
    } else if found.iter().all(|f| f.1 == *first) {
        vec![(layer.text.len().max(1), Some(first))]
    } else {
        Vec::new()
    };
    layer.paragraphs = overlay(std::mem::take(&mut layer.paragraphs), &segs, apply);
}

/// The spacing ranges of a paragraph, in the order of [`ParagraphStyle`]'s `word_spacing`, `letter_spacing` and
/// `glyph_scaling`; one the file lacks or does not hold as three numbers is `None`.
type Ranges = [Option<SpacingRange>; 3];

/// The `WordSpacing`, `LetterSpacing` and `GlyphSpacing` of the engine data, and the `/17`, `/18` and `/19` of the
/// shared block, as the import reads them (three finite numbers).
const SPACING_NAMES: [&str; 3] = ["WordSpacing", "LetterSpacing", "GlyphSpacing"];
const SPACING_NUMBERS: [&str; 3] = ["17", "18", "19"];

fn spacing_range(v: &E) -> Option<SpacingRange> {
    let [minimum, desired, maximum] = v.as_array()? else { return None };
    let number = |v: &E| v.as_f64().map(|v| v as f32).filter(|v| v.is_finite());
    Some(SpacingRange { minimum: number(minimum)?, desired: number(desired)?, maximum: number(maximum)? })
}

fn set_ranges(style: &mut ParagraphStyle, ranges: &Ranges) {
    let fields = [&mut style.word_spacing, &mut style.letter_spacing, &mut style.glyph_scaling];
    for (field, range) in fields.into_iter().zip(ranges) {
        if let Some(range) = range {
            *field = *range;
        }
    }
}

/// The spacing ranges of `engine`'s paragraph runs over the layer's paragraphs ([`engine_values`]); a range a run lacks
/// leaves the value as it is.
fn engine_spacing(layer: &mut TextLayer, engine: &E, txt: Option<&str>) {
    let read = |look: Look| -> Ranges { SPACING_NAMES.map(|name| look(name).and_then(spacing_range)) };
    engine_values(layer, engine, txt, read, set_ranges);
}

/// The text and paragraph runs (`/5 /0`) of the numbered `Txt2` object that `tysh`'s `TextIndex`
/// names.
fn txt2_paragraph_runs<'a>(tysh: &craft_psd::text::envelope::TySh, txt2: &'a E) -> Option<(&'a str, &'a [E])> {
    let index = match tysh.text.get("TextIndex") {
        Some(D::Integer(i)) => usize::try_from(*i).ok()?,
        _ => return None,
    };
    let model = txt2.path(&["1", "1"]).and_then(E::as_array)?.get(index)?.get("0")?;
    Some((model.get("0").and_then(E::as_str)?, model.path(&["5", "0"]).and_then(E::as_array)?))
}

/// Capitalized words (`/15`, on when a run lacks it) of the `Txt2` paragraph runs `runs` for the
/// whole layer, when every run says the same.
fn txt2_capitalized(layer: &mut TextLayer, runs: &[E]) {
    if runs.len() > MAX_RUNS {
        return;
    }
    let flags: Vec<bool> = runs.iter().map(|r| r.path(&["0", "0", "5", "15"]).and_then(E::as_bool).unwrap_or(true)).collect();
    let Some(&first) = flags.first() else { return };
    if flags.iter().any(|f| *f != first) {
        return;
    }
    let segs = [(layer.text.len().max(1), Some(&first))];
    layer.paragraphs = overlay(std::mem::take(&mut layer.paragraphs), &segs, |style, on| style.hyphenate_capitalized = *on);
}

/// The limits (`/10` to `/15`) of the `Txt2` paragraph runs `runs` over the layer's paragraphs; a
/// key a run lacks leaves the value as it is.
fn txt2_limits(layer: &mut TextLayer, text: &str, runs: &[E]) {
    let lens = byte_lengths(text, &runs.iter().map(|r| r.get("1").and_then(E::as_f64).unwrap_or(0.0)).collect::<Vec<_>>());
    let segs: Vec<(usize, Option<&E>)> = lens.into_iter().zip(runs.iter().map(|r| r.path(&["0", "0", "5"]))).collect();
    layer.paragraphs = overlay(std::mem::take(&mut layer.paragraphs), &segs, |style, p| {
        let set = |key: &str, field: &mut u32| *field = p.get(key).and_then(count).unwrap_or(*field);
        set("10", &mut style.hyphenate_word_size);
        set("11", &mut style.hyphenate_after_first);
        set("12", &mut style.hyphenate_before_last);
        set("13", &mut style.hyphenate_limit);
        style.hyphenation_zone = p.get("14").and_then(zone).unwrap_or(style.hyphenation_zone);
        style.hyphenate_capitalized = p.get("15").and_then(E::as_bool).unwrap_or(style.hyphenate_capitalized);
    });
}

/// The spacing ranges (`/17` to `/19`) of the `Txt2` paragraph runs `runs` over the layer's paragraphs; a key a run
/// lacks leaves the value as it is.
fn txt2_spacing(layer: &mut TextLayer, text: &str, runs: &[E]) {
    let lens = byte_lengths(text, &runs.iter().map(|r| r.get("1").and_then(E::as_f64).unwrap_or(0.0)).collect::<Vec<_>>());
    let segs: Vec<(usize, Option<Ranges>)> = lens
        .into_iter()
        .zip(runs.iter().map(|r| r.path(&["0", "0", "5"])))
        .map(|(len, p)| (len, p.map(|p| SPACING_NUMBERS.map(|key| p.get(key).and_then(spacing_range)))))
        .collect();
    let segs: Vec<(usize, Option<&Ranges>)> = segs.iter().map(|(len, r)| (*len, r.as_ref())).collect();
    layer.paragraphs = overlay(std::mem::take(&mut layer.paragraphs), &segs, set_ranges);
}

/// `paragraphs` split where the segments `segs` (UTF-8 length, value) change, each piece passed to
/// `apply` with its segment's value; a piece in a segment without one, or past the last segment,
/// keeps its style. Neighbours that end up equal merge.
fn overlay<T>(paragraphs: Vec<ParagraphRun>, segs: &[(usize, Option<&T>)], apply: impl Fn(&mut ParagraphStyle, &T)) -> Vec<ParagraphRun> {
    let segs: Vec<&(usize, Option<&T>)> = segs.iter().filter(|s| s.0 > 0).collect();
    let mut out: Vec<ParagraphRun> = Vec::with_capacity(paragraphs.len());
    let (mut si, mut seg_end) = (0usize, segs.first().map_or(0, |s| s.0));
    let mut at = 0usize;
    for r in paragraphs {
        let (start, end) = (at, at + r.len);
        loop {
            while at >= seg_end && si + 1 < segs.len() {
                si += 1;
                seg_end = seg_end.saturating_add(segs.get(si).map_or(0, |s| s.0));
            }
            let inside = at < seg_end;
            let piece_end = if inside { end.min(seg_end) } else { end };
            let mut style = r.style.clone();
            if let Some(v) = segs.get(si).and_then(|s| s.1).filter(|_| inside) {
                apply(&mut style, v);
            }
            let len = piece_end - at;
            match out.last_mut().filter(|last| last.style == style) {
                Some(last) if at > start => last.len += len,
                _ => out.push(ParagraphRun { len, style }),
            }
            at = piece_end;
            if at >= end {
                break;
            }
        }
    }
    out
}
