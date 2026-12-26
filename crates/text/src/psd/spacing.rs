//! Word spacing, letter spacing and glyph scaling of paragraphs in layered files (#29156): three numbers each (minimum,
//! desired, maximum), as shares. A layer's EngineData and the older text objects (`/DocumentObjects /TextObjects`) name
//! them `WordSpacing`, `LetterSpacing` and `GlyphSpacing`, the numbered text objects `/17`, `/18` and `/19`.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{ParagraphStyle, SpacingRange};

use super::E;
use super::edit::copies_fit_plus;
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
}

/// Sets the ranges in `model`, a numbered text object's: the reference application reads them there before the layer's
/// EngineData.
pub(super) fn set_txt2(model: &mut E, layer: &TextLayer) -> Written {
    set(model, layer, &Shape { runs: ["5", "0"], len: "1", properties: &["0", "0", "5"], keys: NUMBERS })
}

/// Sets the ranges in `model`, an older text object's.
pub(super) fn set_older(model: &mut E, layer: &TextLayer) -> Written {
    set(model, layer, &Shape { runs: ["ParagraphRun", "RunArray"], len: "Length", properties: &["RunData", "ParagraphSheet", "Features"], keys: NAMES })
}

/// Sets the paragraph runs of `model` to the ranges of `layer`'s paragraphs, leaving a run that already says them as it
/// is. A run whose paragraphs differ is split; where that would copy too much, the run loses the ranges, so that no
/// paragraph shows another's.
fn set(model: &mut E, layer: &TextLayer, shape: &Shape) -> Written {
    let paragraphs = layer.paragraph_runs();
    let plain = paragraphs.iter().all(|p| ranges(&p.style) == DEFAULTS);
    let mut written = Written { changed: false, complete: plain };
    if paragraphs.is_empty() {
        return written;
    }
    let [outer, inner] = shape.runs;
    let Some(E::Array(runs)) = model.get_mut(outer).and_then(|r| r.get_mut(inner)) else { return written };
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
    for mut run in std::mem::take(runs) {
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
        if pieces.len() > 1 && (out.len() + pieces.len() > MAX_ENGINE_RUNS || !copies_fit_plus(&run, pieces.len(), 12, 64)) {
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
        written.complete &= *want == DEFAULTS;
        return;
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

/// The properties of a paragraph run.
fn properties<'a>(run: &'a mut E, shape: &Shape) -> Option<&'a mut Vec<(String, E)>> {
    match shape.properties.iter().try_fold(run, |v, key| v.get_mut(key))? {
        E::Dict(entries) => Some(entries),
        _ => None,
    }
}
