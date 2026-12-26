//! Word spacing, letter spacing and glyph scaling of paragraphs in layered files (#29156). A layer's EngineData has them
//! as `WordSpacing`, `LetterSpacing` and `GlyphSpacing`, the document's `Txt2` block as `/17`, `/18` and `/19` of a
//! paragraph run's properties: three numbers each (minimum, desired, maximum), as shares.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{ParagraphStyle, SpacingRange};

use super::E;
use super::edit::copies_fit_plus;
use super::import::{MAX_ENGINE_RUNS, real};

/// The EngineData key, the `Txt2` key and the default of each range.
const KEYS: [(&str, &str, SpacingRange); 3] =
    [("WordSpacing", "17", SpacingRange::WORD), ("LetterSpacing", "18", SpacingRange::LETTER), ("GlyphSpacing", "19", SpacingRange::GLYPH)];

fn ranges(p: &ParagraphStyle) -> [Option<SpacingRange>; 3] {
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

/// Sets the ranges of `style` that `value` (an EngineData property by key) has and that are not the defaults.
pub(super) fn read_engine<'a>(style: &mut ParagraphStyle, value: impl Fn(&str) -> Option<&'a E>) {
    let range = |i: usize| KEYS.get(i).and_then(|(key, _, default)| value(key).and_then(read).filter(|r| r != default));
    (style.word_spacing, style.letter_spacing, style.glyph_scaling) = (range(0), range(1), range(2));
}

/// The EngineData properties of `p`. A range it doesn't state is written as the default, or left out when the paragraph
/// has `kept` properties from its file.
pub(super) fn engine_items(p: &ParagraphStyle) -> [(String, E); 3] {
    let ranges = ranges(p);
    std::array::from_fn(|i| {
        let (key, _, default) = KEYS[i];
        (key.to_string(), array(ranges[i].unwrap_or(default)))
    })
}

/// Takes the ranges `p` doesn't state out of `items`, which go over the properties the paragraph has in its file.
pub(super) fn keep_unstated(items: &mut Vec<(String, E)>, p: &ParagraphStyle) {
    let ranges = ranges(p);
    items.retain(|(key, _)| !KEYS.iter().zip(&ranges).any(|((name, ..), range)| range.is_none() && name == key));
}

/// Sets the paragraph runs of the `Txt2` text model `model` (`/5 /0`) to the ranges `layer`'s paragraphs state: the
/// reference application reads them here before the layer's EngineData. A paragraph that doesn't state one keeps what its
/// run has, or takes the default in a `new` object, which was copied from another layer's. A run whose paragraphs differ
/// is split; where that would copy too much, the run loses the ranges, so that no paragraph shows another's.
pub(super) fn set_txt2(model: &mut E, layer: &TextLayer, new: bool) {
    let paragraphs = layer.paragraph_runs();
    if !new && paragraphs.iter().all(|p| ranges(&p.style) == [None; 3]) {
        return;
    }
    let Some(E::Array(runs)) = model.get_mut("5").and_then(|r| r.get_mut("0")) else { return };
    // Each paragraph run's end in UTF-16 units (the text's last break belongs to the last one).
    let (mut byte, mut at) = (0usize, 0i64);
    let ends: Vec<(i64, [Option<SpacingRange>; 3])> = paragraphs
        .iter()
        .map(|p| {
            let end = byte.saturating_add(p.len).min(layer.text.len());
            at += layer.text.get(byte..end).map_or(0, |s| s.encode_utf16().count() as i64);
            byte = end;
            let stated = ranges(&p.style);
            (at, if new { std::array::from_fn(|i| Some(stated[i].unwrap_or(KEYS[i].2))) } else { stated })
        })
        .collect();
    let mut out = Vec::with_capacity(runs.len());
    let (mut start, mut first) = (0i64, 0usize);
    for mut run in std::mem::take(runs) {
        let Some(len) = run.get("1").and_then(E::as_i64).filter(|n| *n >= 0) else {
            out.push(run);
            continue;
        };
        let end = start.saturating_add(len);
        while first + 1 < ends.len() && ends[first].0 <= start {
            first += 1;
        }
        // The paragraphs in this run, neighbours with the same ranges as one piece.
        let mut pieces: Vec<(i64, [Option<SpacingRange>; 3])> = Vec::new();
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
        if pieces.len() > 1 && (out.len() + pieces.len() > MAX_ENGINE_RUNS || !copies_fit_plus(&run, pieces.len(), 12, 16)) {
            if let Some(E::Dict(props)) = properties(&mut run) {
                props.retain(|(key, _)| !KEYS.iter().any(|(_, name, _)| name == key));
            }
            out.push(run);
        } else {
            let mut from = start;
            for (to, want) in pieces {
                let mut piece = run.clone();
                if to - from != len {
                    piece.set("1", E::Int(to - from));
                }
                from = to;
                if let Some(props) = properties(&mut piece) {
                    for ((_, key, _), want) in KEYS.iter().zip(want) {
                        if let Some(want) = want.filter(|w| props.get(key).and_then(read) != Some(*w)) {
                            props.set(key, array(want));
                        }
                    }
                }
                out.push(piece);
            }
        }
        start = end;
    }
    *runs = out;
}

/// The properties of a `Txt2` paragraph run.
fn properties(run: &mut E) -> Option<&mut E> {
    run.get_mut("0")?.get_mut("0")?.get_mut("5").filter(|p| matches!(p, E::Dict(_)))
}
