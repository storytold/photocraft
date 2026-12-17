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
//! Each line here breaks only where parley's own line breaker may: after a space, after a hyphen,
//! slash or dash, at a zero-width space, between emoji and so on (the opportunities are read
//! off parley itself). A hard line (text up to an explicit line break) falls back to parley's
//! greedy breaking when a word is wider than the line (which then breaks inside the word), when
//! its best plan needs more lines than greedy breaking does, or when planning it would take too
//! long; the other hard lines of the paragraph are still planned. The whole paragraph keeps
//! greedy breaking for right-to-left text, for text in a script that breaks between characters
//! without spaces (CJK ideographs, kana, Bopomofo and Yi with their punctuation and full-width
//! forms, Thai, Lao, Khmer and Myanmar), and when the replayed breaks don't come out as planned.
//! The caller keeps paragraphs with tabs on greedy breaking too.

use parley::{BreakReason, Layout, PositionedLayoutItem, YieldData};

use super::RunBrush;

/// Slack on each planned line's width, so the greedy breaker the plan is replayed through keeps
/// the planned last word on the line despite rounding in its running advance.
const FIT_SLACK: f32 = 0.05;

/// The most candidate pairs the search weighs for one hard line; a hard line with so many words
/// per line that it would take longer is broken greedily instead.
const PLAN_STEP_LIMIT: usize = 10_000_000;

/// One hard line (text up to an explicit line break) as break candidates: the places a line may
/// begin, each at a line-break opportunity of parley's.
struct HardLine {
    /// Byte offset of each candidate line start; `starts[0]` is the hard line's start.
    starts: Vec<usize>,
    /// Byte offset where the hard line ends (after its line break).
    end: usize,
    /// Advance at each candidate start.
    start_x: Vec<f64>,
    /// Advance at the end of the text before each candidate, trailing spaces excluded; the last
    /// entry is for the end of the hard line.
    content_end_x: Vec<f64>,
    /// Advance of the first space after each `content_end_x`, 0 where no space follows.
    trail: Vec<f64>,
}

/// One planned line: where it starts, its width with the indent (content only), and the advance of
/// the first space after it.
struct PlannedLine {
    start: usize,
    width: f64,
    trail: f64,
}

/// Breaks `layout` (laid out from `text`) into lines of at most `avail` px (the first line
/// `indent` px shorter, as parley indents it), choosing the breaks for each hard line together
/// (see the module docs). Falls back to greedy breaking where the plan can't apply.
pub(super) fn break_every_line(layout: &mut Layout<RunBrush>, text: &str, avail: f32, indent: f32) {
    // Breaking at no width at all gives a line per break opportunity: parley breaks before a
    // cluster at a regular opportunity (inside a word, only at an emergency one), and after a
    // space it hangs.
    layout.break_all_lines(Some(0.0));
    let opportunities = opportunities(layout);
    layout.break_all_lines(None);
    let Some(hard) = hard_lines(layout, text, &opportunities) else {
        layout.break_all_lines(Some(avail));
        return;
    };
    let plans: Vec<Option<Vec<PlannedLine>>> = hard.iter().enumerate().map(|(n, h)| plan(h, avail.into(), if n == 0 { indent.into() } else { 0.0 })).collect();
    replay(layout, avail, &plans);
    let ok = hard.iter().zip(&plans).all(|(h, plan)| {
        let Some(plan) = plan else { return true };
        let want = plan.iter().map(|l| skip_spaces(text, l.start, h.end));
        // A hard line's lines start before its end, except the empty line after a paragraph that
        // ends with a forced line break, which starts at its end.
        let within = |s: usize| (h.starts[0]..h.end).contains(&s) || (h.starts[0] == h.end && s == h.end);
        let got = layout.lines().map(|l| l.text_range().start).filter(|&s| within(s)).map(|s| skip_spaces(text, s, h.end));
        want.eq(got)
    });
    if !ok {
        layout.break_all_lines(Some(avail));
    }
}

/// Where `at` is once the spaces from it on are skipped (no further than `end`): a line that
/// starts on a space hung from the line before reads as starting after it.
fn skip_spaces(text: &str, at: usize, end: usize) -> usize {
    let Some(rest) = text.get(at..end.min(text.len())) else { return at };
    at + rest.len() - rest.trim_start_matches(' ').len()
}

/// The byte offsets where a line may start (not counting the start of a hard line), from a layout
/// broken at no width.
fn opportunities(layout: &Layout<RunBrush>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut prev_regular = false;
    for line in layout.lines() {
        if prev_regular {
            out.push(line.text_range().start);
        }
        prev_regular = line.break_reason() == BreakReason::Regular;
    }
    out
}

/// The hard lines of `layout` broken without a width limit (one line each), as break candidates;
/// `None` when the paragraph has right-to-left runs, text that breaks without spaces or inline
/// boxes.
fn hard_lines(layout: &Layout<RunBrush>, text: &str, opportunities: &[usize]) -> Option<Vec<HardLine>> {
    let mut out = Vec::new();
    for line in layout.lines() {
        let range = line.text_range();
        let mut h = HardLine { starts: vec![range.start], end: range.end, start_x: vec![0.0], content_end_x: Vec::new(), trail: Vec::new() };
        let (mut x, mut content_x, mut trail) = (0.0f64, 0.0f64, 0.0f64);
        let (mut after_space, mut seen_content) = (false, false);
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
                let start = c.text_range().start;
                let ch = text.get(start..)?.chars().next()?;
                if breaks_without_space(ch) {
                    return None;
                }
                let space = ch == ' ';
                let hard_break = c.is_hard_line_break();
                if !space && !hard_break && seen_content && opportunities.binary_search(&start).is_ok() {
                    h.starts.push(start);
                    h.start_x.push(x);
                    h.content_end_x.push(content_x);
                    h.trail.push(trail);
                }
                let advance = f64::from(c.advance());
                x += advance;
                if !space && !hard_break {
                    content_x = x;
                    trail = 0.0;
                    seen_content = true;
                } else if space && !after_space {
                    trail = advance;
                }
                after_space = space;
            }
        }
        h.content_end_x.push(content_x);
        h.trail.push(trail);
        out.push(h);
    }
    Some(out)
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

/// The lines of `h` as planned: the least summed square of the space left on each line but the
/// last. `None` (greedy breaking) when a word is wider than the line, when the best plan takes
/// more lines than greedy breaking does, or when the search would take too long.
fn plan(h: &HardLine, avail: f64, first_indent: f64) -> Option<Vec<PlannedLine>> {
    let n = h.starts.len();
    // A hard line that fits its first line leaves no break to choose (and the search below would
    // try every pair of candidates for it).
    let whole = h.content_end_x[n - 1];
    if whole <= avail - first_indent {
        return Some(vec![PlannedLine { start: h.starts[0], width: whole + first_indent, trail: h.trail[n - 1] }]);
    }
    let limit_of = |i: usize| if i == 0 { avail - first_indent } else { avail };
    // best[i]: (cost, next break) of setting the text from candidate i on; index n is the end.
    let mut best: Vec<Option<(f64, usize)>> = vec![None; n + 1];
    best[n] = Some((0.0, n));
    let mut steps = 0usize;
    for i in (0..n).rev() {
        let limit = limit_of(i);
        let mut pick: Option<(f64, usize)> = None;
        for j in i + 1..=n {
            steps += 1;
            if steps > PLAN_STEP_LIMIT {
                return None;
            }
            let width = h.content_end_x[j - 1] - h.start_x[i];
            if width > limit {
                break;
            }
            let Some((rest, _)) = best[j] else { continue };
            let left = limit - width;
            let cost = rest + if j == n { 0.0 } else { left * left };
            if pick.is_none_or(|(c, _)| cost < c) {
                pick = Some((cost, j));
            }
        }
        best[i] = pick;
    }
    // The lines greedy breaking would set: each takes as many candidates as fit.
    let mut greedy = 0usize;
    let mut i = 0;
    while i < n {
        let limit = limit_of(i);
        let mut j = i + 1;
        while j <= n && h.content_end_x[j - 1] - h.start_x[i] <= limit {
            j += 1;
        }
        // `j - 1` is the last candidate that fit.
        i = (j - 1).max(i + 1);
        greedy += 1;
    }
    let mut lines = Vec::new();
    let mut i = 0;
    while i < n {
        let (_, j) = best[i]?;
        let width = h.content_end_x[j - 1] - h.start_x[i];
        lines.push(PlannedLine { start: h.starts[i], width: width + if i == 0 { first_indent } else { 0.0 }, trail: h.trail[j - 1] });
        i = j;
    }
    (lines.len() <= greedy).then_some(lines)
}

/// Breaks `layout` with each planned line's own maximum width (indent included for the first
/// line), aligning every line in the full `avail` the way greedy breaking at `avail` would. A hard
/// line without a plan is broken greedily at `avail`.
fn replay(layout: &mut Layout<RunBrush>, avail: f32, plans: &[Option<Vec<PlannedLine>>]) {
    let mut br = layout.break_lines();
    br.state_mut().set_layout_max_advance(f32::INFINITY);
    'hard: for plan in plans {
        let Some(plan) = plan else {
            // Up to the line break that ends the hard line.
            br.state_mut().set_line_max_advance(avail);
            loop {
                let Some(y) = br.break_next() else { break 'hard };
                br.set_prior_line_width(avail);
                if !matches!(y, YieldData::LineBreak(d) if matches!(d.reason, BreakReason::Regular | BreakReason::Emergency)) {
                    break;
                }
            }
            continue;
        };
        for (n, line) in plan.iter().enumerate() {
            // The line before a hard break, and the paragraph's last, may run to the full width;
            // the others have room for the space that ends them (so that it counts for justifying)
            // and no more than the slack for the next word.
            let width = if n + 1 == plan.len() { avail } else { (line.width + line.trail) as f32 + FIT_SLACK };
            br.state_mut().set_line_max_advance(width);
            if br.break_next().is_none() {
                break 'hard;
            }
            br.set_prior_line_width(avail);
        }
    }
    br.state_mut().set_line_max_advance(avail);
    while br.break_next().is_some() {
        br.set_prior_line_width(avail);
    }
    br.finish();
}

#[cfg(test)]
mod tests {
    use super::{HardLine, PLAN_STEP_LIMIT, breaks_without_space, plan};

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

    /// A hard line with very many words on each line takes no time-consuming search: it is
    /// broken greedily instead.
    #[test]
    fn a_search_over_very_many_words_per_line_gives_way_to_greedy_breaking() {
        // Every word fits the line and about 2500 of them fill it, so the search weighs some
        // 2 * 10^7 candidate pairs; without the budget this hard line plans as a few lines.
        let words = (PLAN_STEP_LIMIT as f64).sqrt() as usize * 3;
        let tiny = 0.1;
        let h = HardLine {
            starts: (0..words).collect(),
            end: words,
            start_x: (0..words).map(|k| k as f64 * tiny).collect(),
            content_end_x: (0..words).map(|k| (k + 1) as f64 * tiny).collect(),
            trail: vec![0.0; words],
        };
        assert!(plan(&h, 250.0, 0.0).is_none());
        // A few words with the same shape are planned.
        let few = HardLine { starts: vec![0, 1, 2], end: 3, start_x: vec![0.0, 100.0, 200.0], content_end_x: vec![90.0, 190.0, 290.0], trail: vec![0.0; 3] };
        assert_eq!(plan(&few, 250.0, 0.0).map(|lines| lines.len()), Some(2));
    }
}
