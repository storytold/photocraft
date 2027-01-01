//! Re-resolves the text of a document against changed character and paragraph styles. The style commands
//! (`type.characterStyle.*`, `type.paragraphStyle.*`) and Load Default Type Styles share it.

use photocraft_color::PixelFormat;
use photocraft_doc::text::{CharStyle, ParagraphRun, ParagraphStyle, TextRun};
use photocraft_doc::{Document, LayerContent, LayerId, TextLayer, TextStyles};
use photocraft_geom::Rect;

use crate::type_cmds::{refresh_at, refresh_checked_at, refresh_undrawn};

const FAMILY: &str = photocraft_text::fonts::DEFAULT_FAMILY;

/// What to do to the targeted text while re-resolving against new styles.
#[derive(Clone, Copy, Default)]
pub struct Op {
    /// Set the character style of the range (`Some(None)` = "None").
    pub set_char: Option<Option<u32>>,
    /// Set the paragraph style of paragraphs touching the range (`Some(None)` = Basic).
    pub set_para: Option<Option<u32>>,
    /// Drop character overrides in the range.
    pub clear_char: bool,
    /// Drop paragraph overrides of paragraphs touching the range.
    pub clear_para: bool,
}

/// The paragraphs of `t`: byte range, style, and whether a paragraph change to `range` (`None` = the whole layer)
/// reaches it. A caret reaches the paragraph it is in; at the end of the text that is every paragraph that ends there.
pub fn reached_paragraphs(t: &TextLayer, range: Option<(usize, usize)>) -> Vec<(std::ops::Range<usize>, ParagraphStyle, bool)> {
    let (a, b) = range.unwrap_or((0, t.text.len()));
    let runs = t.paragraph_runs();
    let starts: Vec<usize> = runs
        .iter()
        .scan(0, |acc, r| {
            let s = *acc;
            *acc += r.len;
            Some(s)
        })
        .collect();
    photocraft_text::layout::split_paragraphs(&t.text)
        .into_iter()
        .map(|pr| {
            let style = runs[starts.iter().rposition(|&s| s <= pr.start).unwrap_or(0)].style.clone();
            let reached = range.is_none() || (pr.start < b && pr.end > a) || (a == b && a >= pr.start && (a < pr.end || pr.end == t.text.len()));
            (pr, style, reached)
        })
        .collect()
}

/// Re-resolves every run and paragraph of `t` against `new` (keeping overrides made against
/// `old`), applying `op` to bytes `a..b`. `None` when no style changed, and then `t` stays exactly as it was: the
/// runs a file stored can be cut differently and cover the closing paragraph mark, which is no change of its look. Else
/// whether the layer has to be drawn anew (not for the kinsoku and mojikumi sets alone).
fn restyle(t: &mut TextLayer, old: &TextStyles, new: &TextStyles, range: Option<(usize, usize)>, op: Op) -> Option<bool> {
    let stored = (t.runs.clone(), t.paragraphs.clone());
    let before = styled_runs(t);
    let text = t.text.clone();
    let (a, b) = range.unwrap_or((0, text.len()));
    let whole = range.is_none();
    // Paragraphs.
    let mut paras: Vec<(std::ops::Range<usize>, ParagraphStyle, Option<u32>)> = Vec::new(); // range, new style, old ref
    for (pr, old_p, touches) in reached_paragraphs(t, range) {
        let new_ref = match op.set_para {
            Some(r) if touches => r,
            _ => old_p.style_sheet,
        };
        let np = if op.clear_para && touches { new.resolve_para(new_ref) } else { new.restyle_para(old, &old_p, new_ref) };
        paras.push((pr, np, old_p.style_sheet));
    }
    // Character runs, split at paragraph boundaries and the range edges.
    let mut cuts: Vec<usize> = paras.iter().map(|p| p.0.start).collect();
    cuts.extend([a, b, text.len()]);
    let mut runs: Vec<(usize, CharStyle)> = Vec::new();
    let mut at = 0;
    for r in t.char_runs() {
        let (rs, re) = (at, at + r.len);
        at = re;
        let mut edges: Vec<usize> = cuts.iter().copied().filter(|&c| c > rs && c < re).collect();
        edges.sort_unstable();
        edges.dedup();
        let mut s0 = rs;
        for e in edges.into_iter().chain(std::iter::once(re)) {
            if e <= s0 && rs != re {
                continue;
            }
            let pi = paras.iter().rposition(|p| p.0.start <= s0).unwrap_or(0);
            let (old_pref, new_pref) = (paras[pi].2, paras[pi].1.style_sheet);
            let inside = whole || (s0 >= a && e <= b && a < b);
            let chr = match op.set_char {
                Some(c) if inside => c,
                _ => r.style.style_sheet,
            };
            let st = if op.clear_char && inside {
                new.resolve_char(new_pref, chr, FAMILY)
            } else {
                new.restyle_char(old, &r.style, old_pref, new_pref, chr, FAMILY)
            };
            match runs.last_mut() {
                Some(last) if last.1 == st => last.0 += e - s0,
                _ => runs.push((e - s0, st)),
            }
            s0 = e;
        }
    }
    let mut pruns: Vec<(usize, ParagraphStyle)> = Vec::new();
    for (r, st, _) in paras {
        match pruns.last_mut() {
            Some(last) if last.1 == st => last.0 += r.len(),
            _ => pruns.push((r.len(), st)),
        }
    }
    if runs.is_empty() {
        let first = t.char_runs().into_iter().next().map(|r| r.style).unwrap_or_default();
        runs.push((0, new.restyle_char(old, &first, None, pruns.first().and_then(|p| p.1.style_sheet), op.set_char.unwrap_or(first.style_sheet), FAMILY)));
    }
    t.runs = runs.into_iter().map(|(len, style)| TextRun { len, style }).collect();
    t.paragraphs = pruns.into_iter().map(|(len, style)| ParagraphRun { len, style }).collect();
    let after = styled_runs(t);
    if after == before {
        (t.runs, t.paragraphs) = stored;
        return None;
    }
    t.sync_summary();
    Some(after.0 != before.0 || without_line_sets(&after.1) != without_line_sets(&before.1))
}

/// `paragraphs` without what the layout does not follow: the link to their style and their kinsoku and mojikumi sets. Runs
/// that are alike then are one.
fn without_line_sets(paragraphs: &[ParagraphRun]) -> Vec<ParagraphRun> {
    let mut out: Vec<ParagraphRun> = Vec::new();
    for p in paragraphs {
        let style = ParagraphStyle { style_sheet: None, kinsoku: Default::default(), mojikumi: Default::default(), ..p.style.clone() };
        match out.last_mut().filter(|last| last.style == style) {
            Some(last) => last.len += p.len,
            None => out.push(ParagraphRun { len: p.len, style }),
        }
    }
    out
}

/// The runs of `t` over exactly its text, neighbours of one style joined.
fn styled_runs(t: &TextLayer) -> (Vec<TextRun>, Vec<ParagraphRun>) {
    let (mut runs, mut paragraphs) = (t.char_runs(), t.paragraph_runs());
    runs.dedup_by(|b, a| a.style == b.style && add_len(&mut a.len, b.len));
    paragraphs.dedup_by(|b, a| a.style == b.style && add_len(&mut a.len, b.len));
    (runs, paragraphs)
}

fn add_len(len: &mut usize, more: usize) -> bool {
    *len += more;
    true
}

/// Replaces the styles of `doc` with `new` and re-renders every type layer that looks different then, applying `op` to
/// `target`. Returns how many layers changed. Shared by history-backed commands and isolated preview documents.
pub fn apply_styles(doc: &mut Document, new: &TextStyles, target: &[Target], op: Op) -> usize {
    let redraw = |_locked, anew, dpi, format, t: &mut TextLayer| {
        if anew {
            refresh_at(dpi, format, t);
        } else {
            refresh_undrawn(dpi, format, t);
        }
        Ok::<(), std::convert::Infallible>(())
    };
    match apply_with(doc, new, target, op, redraw) {
        Ok(changed) => changed,
        Err((_, never)) => match never {},
    }
}

/// Why [`apply_styles_checked`] stopped.
pub(crate) enum Refused {
    /// The text of the layer is too large to draw: its ink rectangle.
    TooLarge(Rect),
    /// The layer is under Lock All (its own or an enclosing group's) and the styles would change its text.
    Locked,
}

/// [`apply_styles`] to the whole document, stopping at the first layer whose text is too large to draw or that is under
/// Lock All and would change: the error is that layer and why. A locked layer the styles leave as it is does not
/// stop it. `doc` is then half changed; the caller drops it.
pub(crate) fn apply_styles_checked(doc: &mut Document, new: &TextStyles) -> Result<usize, (LayerId, Refused)> {
    let redraw = |locked, anew: bool, dpi, format, t: &mut TextLayer| {
        if locked {
            return Err(Refused::Locked);
        }
        if !anew {
            refresh_undrawn(dpi, format, t);
            return Ok(());
        }
        refresh_checked_at(dpi, format, t).map_err(Refused::TooLarge)
    };
    apply_with(doc, new, &[], Op::default(), redraw)
}

fn apply_with<E>(
    doc: &mut Document,
    new: &TextStyles,
    target: &[Target],
    op: Op,
    redraw: impl Fn(bool, bool, f32, PixelFormat, &mut TextLayer) -> Result<(), E>,
) -> Result<usize, (LayerId, E)> {
    let old = doc.text_styles.clone();
    doc.text_styles = new.clone();
    let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
    let ids: Vec<LayerId> = doc.walk().into_iter().filter(|(_, _, l)| matches!(l.content, LayerContent::Text(_))).map(|(_, _, l)| l.id).collect();
    let mut changed = 0;
    for id in ids {
        let locked = doc.effective_locks(id).all;
        let tgt = target.iter().find(|(t, _)| *t == id);
        let Some(LayerContent::Text(t)) = doc.layer_mut(id).map(|l| &mut l.content) else { continue };
        let did = match tgt {
            Some((_, r)) => restyle(t, &old, new, *r, op),
            None => restyle(t, &old, new, Some((0, 0)), Op::default()),
        };
        let Some(anew) = did else { continue };
        redraw(locked, anew, dpi, format, t).map_err(|e| (id, e))?;
        changed += 1;
    }
    Ok(changed)
}

/// A type layer and an optional byte range in it.
pub type Target = (LayerId, Option<(usize, usize)>);
