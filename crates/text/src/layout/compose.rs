//! Paragraph text broken over every line at once (#13403).
//!
//! The reference application's default composer weighs the line breaks of a whole paragraph
//! together instead of filling each line as far as it goes: a word that would just fit at the end
//! of a line moves down when that evens out the ragged edge. Its type in a PSD is laid out that
//! way, so filling lines one at a time moved words between lines the moment a re-layout replaced
//! the file's pixels (entering edit mode). Measured on the Photoshop-authored corpus
//! (`text/paragraph-box-left.psd` and its centred and right-aligned siblings), its breaks are
//! the ones with the least summed square of the space left at the end of each line but the last.
//!
//! Each line here breaks only where a space ends; text that needs any other break opportunity
//! (a word wider than the line, which then breaks inside the word, and any text in a script that
//! breaks between characters without spaces: CJK ideographs and kana, Thai, Lao, Khmer, Myanmar)
//! and right-to-left text keep parley's greedy breaking, as does any paragraph whose replayed
//! breaks don't come out as planned. The caller keeps paragraphs with tabs on greedy breaking too.

use parley::{Layout, PositionedLayoutItem};

use super::RunBrush;

/// Slack on each planned line's width, so the greedy breaker the plan is replayed through keeps
/// the planned last word on the line despite rounding in its running advance.
const FIT_SLACK: f32 = 0.05;

/// One hard line (text up to an explicit line break) as break candidates: the places a line may
/// begin, each after a space.
struct HardLine {
    /// Byte offset of each candidate line start; `starts[0]` is the hard line's start.
    starts: Vec<usize>,
    /// Advance at each candidate start.
    start_x: Vec<f32>,
    /// Advance at the end of the text before each candidate, trailing spaces excluded; the last
    /// entry is for the end of the hard line.
    content_end_x: Vec<f32>,
}

/// Breaks `layout` into lines of at most `avail` px (the first line `indent` px shorter, as
/// parley indents it), choosing the breaks for each hard line together (see the module docs).
/// Falls back to greedy breaking where the plan can't apply.
pub(super) fn break_every_line(layout: &mut Layout<RunBrush>, avail: f32, indent: f32) {
    layout.break_all_lines(None);
    let Some(hard) = hard_lines(layout) else {
        layout.break_all_lines(Some(avail));
        return;
    };
    let mut widths: Vec<f32> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    for h in &hard {
        let first = widths.is_empty();
        let Some(plan) = plan(h, avail, if first { indent } else { 0.0 }) else {
            layout.break_all_lines(Some(avail));
            return;
        };
        for (n, &(start, width)) in plan.iter().enumerate() {
            starts.push(start);
            // The line before a hard break, and the paragraph's last, may run to the full width.
            widths.push(if n + 1 == plan.len() { avail } else { width + FIT_SLACK });
        }
    }
    replay(layout, avail, &widths);
    let got: Vec<usize> = layout.lines().map(|l| l.text_range().start).collect();
    if got != starts {
        layout.break_all_lines(Some(avail));
    }
}

/// The hard lines of `layout` broken without a width limit (one line each), as break candidates;
/// `None` when the paragraph has right-to-left runs, text that breaks without spaces or inline
/// boxes.
fn hard_lines(layout: &Layout<RunBrush>) -> Option<Vec<HardLine>> {
    let mut out = Vec::new();
    for line in layout.lines() {
        let mut h = HardLine { starts: vec![line.text_range().start], start_x: vec![0.0], content_end_x: Vec::new() };
        let (mut x, mut content_x, mut after_space) = (0.0f32, 0.0f32, false);
        // A run comes as one glyph run per style (a colour change splits it), and each of them
        // hands back the whole run: visit every run once.
        let mut seen: Vec<usize> = Vec::new();
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(gr) = item else { return None };
            let run = gr.run();
            if seen.contains(&run.index()) {
                continue;
            }
            seen.push(run.index());
            if run.is_rtl() {
                return None;
            }
            for c in run.clusters() {
                let ch = c.source_char();
                if breaks_without_space(ch) {
                    return None;
                }
                let space = breaking_space(ch);
                if !space && after_space && !c.is_hard_line_break() {
                    h.starts.push(c.text_range().start);
                    h.start_x.push(x);
                    h.content_end_x.push(content_x);
                }
                x += c.advance();
                if !space && !c.is_hard_line_break() {
                    content_x = x;
                }
                after_space = space;
            }
        }
        h.content_end_x.push(content_x);
        out.push(h);
    }
    Some(out)
}

/// Whether `c` is a space a line may break after (not a no-break space).
fn breaking_space(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{2007}' | '\u{202f}') && !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Whether `c` is in a script whose lines break between characters without a space: CJK
/// ideographs, kana (with the extended and supplementary kana blocks), Bopomofo and Yi, their
/// punctuation and full-width forms, and Thai, Lao, Myanmar (with Myanmar Extended-A and -B) and
/// Khmer. Hangul isn't one: it breaks at spaces (`WordBreak::KeepAll`, #5959).
fn breaks_without_space(c: char) -> bool {
    matches!(
        c,
        '\u{0E00}'..='\u{0EFF}'
            | '\u{1000}'..='\u{109F}'
            | '\u{1780}'..='\u{17FF}'
            | '\u{19E0}'..='\u{19FF}'
            | '\u{2E80}'..='\u{312F}'
            | '\u{3190}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{A000}'..='\u{A4CF}'
            | '\u{A9E0}'..='\u{A9FF}'
            | '\u{AA60}'..='\u{AA7F}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE30}'..='\u{FE4F}'
            | '\u{FF00}'..='\u{FF9F}'
            | '\u{FFE0}'..='\u{FFEF}'
            | '\u{1AFF0}'..='\u{1B16F}'
            | '\u{20000}'..='\u{3FFFF}'
    )
}

/// The lines of `h` as (start byte, content width), least summed square of the space left on
/// each line but the last; `None` when a word is wider than the line.
fn plan(h: &HardLine, avail: f32, first_indent: f32) -> Option<Vec<(usize, f32)>> {
    let n = h.starts.len();
    // A hard line that fits its first line leaves no break to choose (and the search below would
    // try every pair of candidates for it).
    let whole = h.content_end_x[n - 1];
    if whole <= avail - first_indent {
        return Some(vec![(h.starts[0], whole + first_indent)]);
    }
    // best[i]: (cost, next break) of setting the text from candidate i on; index n is the end.
    let mut best: Vec<Option<(f64, usize)>> = vec![None; n + 1];
    best[n] = Some((0.0, n));
    for i in (0..n).rev() {
        let limit = if i == 0 { avail - first_indent } else { avail };
        let mut pick: Option<(f64, usize)> = None;
        for j in i + 1..=n {
            let width = h.content_end_x[j - 1] - h.start_x[i];
            if width > limit {
                break;
            }
            let Some((rest, _)) = best[j] else { continue };
            let left = f64::from(limit - width);
            let cost = rest + if j == n { 0.0 } else { left * left };
            if pick.is_none_or(|(c, _)| cost < c) {
                pick = Some((cost, j));
            }
        }
        best[i] = pick;
    }
    let mut lines = Vec::new();
    let mut i = 0;
    while i < n {
        let (_, j) = best[i]?;
        let width = h.content_end_x[j - 1] - h.start_x[i];
        lines.push((h.starts[i], width + if i == 0 { first_indent } else { 0.0 }));
        i = j;
    }
    Some(lines)
}

/// Breaks `layout` with each line's own maximum width (`widths`, indent included for the first
/// line), aligning every line in the full `avail` the way greedy breaking at `avail` would.
fn replay(layout: &mut Layout<RunBrush>, avail: f32, widths: &[f32]) {
    let mut br = layout.break_lines();
    br.state_mut().set_layout_max_advance(f32::INFINITY);
    for &w in widths {
        br.state_mut().set_line_max_advance(w);
        if br.break_next().is_none() {
            break;
        }
        br.set_prior_line_width(avail);
    }
    while br.break_next().is_some() {
        br.set_prior_line_width(avail);
    }
    br.finish();
}

#[cfg(test)]
mod tests {
    use super::breaks_without_space;

    /// The first and last code point of every kana and Myanmar block (Unicode 15.1 block
    /// boundaries): text in any of them breaks between characters, so it takes greedy breaking.
    #[test]
    fn kana_and_myanmar_blocks_break_without_spaces() {
        let blocks = [
            ("Hiragana", '\u{3040}', '\u{309F}'),
            ("Katakana", '\u{30A0}', '\u{30FF}'),
            ("Katakana Phonetic Extensions", '\u{31F0}', '\u{31FF}'),
            ("Halfwidth Katakana", '\u{FF65}', '\u{FF9F}'),
            ("Kana Extended-B", '\u{1AFF0}', '\u{1AFFF}'),
            ("Kana Supplement", '\u{1B000}', '\u{1B0FF}'),
            ("Kana Extended-A", '\u{1B100}', '\u{1B12F}'),
            ("Small Kana Extension", '\u{1B130}', '\u{1B16F}'),
            ("Myanmar", '\u{1000}', '\u{109F}'),
            ("Myanmar Extended-B", '\u{A9E0}', '\u{A9FF}'),
            ("Myanmar Extended-A", '\u{AA60}', '\u{AA7F}'),
        ];
        for (name, first, last) in blocks {
            assert!(breaks_without_space(first), "{name} starts at U+{:04X}, which breaks only at spaces", u32::from(first));
            assert!(breaks_without_space(last), "{name} ends at U+{:04X}, which breaks only at spaces", u32::from(last));
        }
    }

    /// Hangul and Latin break at spaces, so they keep the planned breaks.
    #[test]
    fn hangul_and_latin_break_at_spaces() {
        for c in ['a', 'Z', '\u{AC00}', '\u{D7A3}', '\u{1100}', '\u{3131}'] {
            assert!(!breaks_without_space(c), "U+{:04X} breaks only at spaces", u32::from(c));
        }
    }
}
