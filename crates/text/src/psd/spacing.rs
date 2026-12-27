//! Word spacing, letter spacing and glyph scaling of paragraphs in layered files (#29156): three numbers each (minimum,
//! desired, maximum), as shares. A layer's EngineData and the older text objects (`/DocumentObjects /TextObjects`) name
//! them `WordSpacing`, `LetterSpacing` and `GlyphSpacing`, the numbered text objects `/17`, `/18` and `/19`.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{ParagraphStyle, SpacingRange};

use super::E;
use super::build::set_paragraph_keys;
use super::edit::CopyBudget;
use super::import::{MAX_ENGINE_RUNS, real};

const NAMES: [&str; 3] = ["WordSpacing", "LetterSpacing", "GlyphSpacing"];
const NUMBERS: [&str; 3] = ["17", "18", "19"];
/// What a paragraph without the key has.
const DEFAULTS: [SpacingRange; 3] = [SpacingRange::WORD, SpacingRange::LETTER, SpacingRange::GLYPH];

type Ranges = [SpacingRange; 3];

fn ranges(p: &ParagraphStyle) -> Ranges {
    [p.word_spacing, p.letter_spacing, p.glyph_scaling]
}

fn array(r: SpacingRange) -> E {
    E::Array(vec![real(r.minimum), real(r.desired), real(r.maximum)])
}

fn read(v: &E) -> Option<SpacingRange> {
    let [minimum, desired, maximum] = v.as_array()? else { return None };
    let number = |v: &E| v.as_f64().map(|v| v as f32).filter(|v| v.is_finite());
    Some(SpacingRange { minimum: number(minimum)?, desired: number(desired)?, maximum: number(maximum)? })
}

/// Sets the ranges of `style` that `value` (an EngineData property by key) has.
pub(super) fn read_engine<'a>(style: &mut ParagraphStyle, value: impl Fn(&str) -> Option<&'a E>) {
    let fields = [&mut style.word_spacing, &mut style.letter_spacing, &mut style.glyph_scaling];
    for (name, field) in NAMES.into_iter().zip(fields) {
        if let Some(range) = value(name).and_then(read) {
            *field = range;
        }
    }
}

/// The EngineData properties of `p`.
pub(super) fn engine_items(p: &ParagraphStyle) -> impl Iterator<Item = (String, E)> {
    NAMES.into_iter().zip(ranges(p)).map(|(name, range)| (name.to_string(), array(range)))
}

/// What writing the ranges into a text object did.
pub(super) struct Written {
    /// The object's paragraph runs are no longer what they were.
    pub changed: bool,
    /// The object now says every paragraph's ranges.
    pub complete: bool,
}

/// Where a kind of text object keeps its paragraph runs, a run's length and properties, and the ranges in those.
struct Shape {
    runs: [&'static str; 2],
    len: &'static str,
    properties: &'static [&'static str],
    keys: [&'static str; 3],
    /// Whether a model without paragraph runs, or a run without a settings dictionary, is given them to hold ranges
    /// that are not the defaults. Only the numbered objects are: an older object's missing settings are no evidence of
    /// an edit, the layer's EngineData holds the ranges there.
    create: bool,
}

/// Sets the ranges in `model`, a numbered text object's: the reference application reads them there before the layer's
/// EngineData.
pub(super) fn set_txt2(model: &mut E, layer: &TextLayer) -> Written {
    set(model, layer, &Shape { runs: ["5", "0"], len: "1", properties: &["0", "0", "5"], keys: NUMBERS, create: true })
}

/// Sets the ranges in `model`, an older text object's.
pub(super) fn set_older(model: &mut E, layer: &TextLayer) -> Written {
    set(
        model,
        layer,
        &Shape { runs: ["ParagraphRun", "RunArray"], len: "Length", properties: &["RunData", "ParagraphSheet", "Features"], keys: NAMES, create: false },
    )
}

/// Sets the paragraph runs of `model` to the ranges of `layer`'s paragraphs, leaving a run that already says them as it
/// is. A run whose paragraphs differ is split; where the copies of all the runs split in the object would be too large together, or leave more runs than the import reads
/// (counting the runs still to come), the run loses the ranges, so that no paragraph shows another's. A numbered object
/// with no paragraph runs, or a run with no settings, is given them when a paragraph's ranges are not the defaults; an
/// older object's are left as they are.
fn set(model: &mut E, layer: &TextLayer, shape: &Shape) -> Written {
    let paragraphs = layer.paragraph_runs();
    let plain = paragraphs.iter().all(|p| ranges(&p.style) == DEFAULTS);
    let mut written = Written { changed: false, complete: plain };
    if paragraphs.is_empty() {
        return written;
    }
    let [outer, inner] = shape.runs;
    if shape.create && !plain {
        written.changed |= give_runs(model);
    }
    let Some(E::Array(runs)) = model.get_mut(outer).and_then(|r| r.get_mut(inner)) else {
        // An older object without paragraph runs says nothing about the ranges: the layer's EngineData holds them.
        written.complete |= !shape.create;
        return written;
    };
    written.complete = true;
    // Each paragraph run's end in UTF-16 units (the text's last break belongs to the last one).
    let (mut byte, mut at) = (0usize, 0i64);
    let ends: Vec<(i64, Ranges)> = paragraphs
        .iter()
        .map(|p| {
            let end = byte.saturating_add(p.len).min(layer.text.len());
            at += layer.text.get(byte..end).map_or(0, |s| s.encode_utf16().count() as i64);
            byte = end;
            (at, ranges(&p.style))
        })
        .collect();
    let mut out = Vec::with_capacity(runs.len());
    let (mut start, mut first) = (0i64, 0usize);
    // The import reads this many runs and no more: a list the file has longer is not made longer.
    let total = runs.len();
    let most_runs = MAX_ENGINE_RUNS.max(total);
    // The copies of all the runs split here fit one allowance together, not one each.
    let mut copies = CopyBudget::new();
    for (n, mut run) in std::mem::take(runs).into_iter().enumerate() {
        let Some(len) = run.get(shape.len).and_then(E::as_i64).filter(|n| *n >= 0) else {
            written.complete &= plain;
            out.push(run);
            continue;
        };
        let end = start.saturating_add(len);
        while first + 1 < ends.len() && ends.get(first).is_some_and(|e| e.0 <= start) {
            first += 1;
        }
        // The paragraphs in this run, neighbours with the same ranges as one piece.
        let mut pieces: Vec<(i64, Ranges)> = Vec::new();
        for (i, &(to, want)) in ends.iter().enumerate().skip(first) {
            let to = if i + 1 == ends.len() { end } else { to.min(end) };
            match pieces.last_mut().filter(|p| p.1 == want) {
                Some(p) => p.0 = to,
                None => pieces.push((to, want)),
            }
            if to >= end {
                break;
            }
        }
        // An older object's run without settings is no evidence of an edit: it is left as it is, not split.
        if !shape.create && properties(&mut run, shape).is_none() {
            out.push(run);
            start = end;
            continue;
        }
        // The runs after this one are kept, one each at least.
        let to_come = total - n - 1;
        if pieces.len() > 1 && (out.len() + pieces.len() + to_come > most_runs || !copies.take(&run, pieces.len(), 12, 64)) {
            written.complete = false;
            if let Some(properties) = properties(&mut run, shape) {
                let before = properties.len();
                properties.retain(|(key, _)| !shape.keys.contains(&key.as_str()));
                written.changed |= properties.len() != before;
            }
            out.push(run);
        } else if let [(_, want)] = pieces[..] {
            set_run(&mut run, &want, shape, &mut written);
            out.push(run);
        } else {
            written.changed = true;
            let mut from = start;
            for (to, want) in pieces {
                let mut piece = run.clone();
                piece.set(shape.len, E::Int(to - from));
                from = to;
                set_run(&mut piece, &want, shape, &mut written);
                out.push(piece);
            }
        }
        start = end;
    }
    *runs = out;
    // Runs that end before the text does say nothing about the paragraphs after them.
    written.complete &= ends.iter().all(|(end, want)| *end <= start || *want == DEFAULTS);
    written
}

/// Sets the ranges of one paragraph run that differ from `want`.
fn set_run(run: &mut E, want: &Ranges, shape: &Shape, written: &mut Written) {
    if properties(run, shape).is_none() {
        if !shape.create || *want == DEFAULTS {
            return;
        }
        set_paragraph_keys(run, &[]);
        written.changed = true;
    }
    let Some(sheet) = shape.properties.iter().try_fold(run, |v, key| v.get_mut(key)) else { return };
    for ((key, want), default) in shape.keys.into_iter().zip(want).zip(DEFAULTS) {
        // A value that can't be read counts as the default, as on import.
        if sheet.get(key).and_then(read).unwrap_or(default) != *want {
            sheet.set(key, array(*want));
            written.changed = true;
        }
    }
}

/// Gives the numbered text object `model` one paragraph run over its whole text when it has none, for [`set`] to split.
/// Whether it did.
fn give_runs(model: &mut E) -> bool {
    if matches!(model.path(&["5", "0"]), Some(E::Array(runs)) if !runs.is_empty()) {
        return false;
    }
    let Some(text) = model.get("0").and_then(E::as_str) else { return false };
    let len = i64::try_from(text.encode_utf16().count()).unwrap_or(i64::MAX);
    let mut run = E::Dict(vec![("1".into(), E::Int(len))]);
    set_paragraph_keys(&mut run, &[]);
    let mut paragraphs = model.get("5").filter(|p| matches!(p, E::Dict(_))).cloned().unwrap_or_else(E::dict);
    paragraphs.set("0", E::Array(vec![run]));
    model.set("5", paragraphs);
    true
}

/// The properties of a paragraph run.
fn properties<'a>(run: &'a mut E, shape: &Shape) -> Option<&'a mut Vec<(String, E)>> {
    match shape.properties.iter().try_fold(run, |v, key| v.get_mut(key))? {
        E::Dict(entries) => Some(entries),
        _ => None,
    }
}
