//! Paragraph text broken over every line at once (#13403).
//!
//! The reference application's every-line composer (a paragraph setting, stored in its PSDs;
//! new text uses the single-line composer) weighs the line breaks of a whole paragraph together instead of filling each line as far as it goes: a word that would just fit at the end
//! of a line moves down when that evens out the ragged edge. Its type in a PSD is laid out that
//! way, so filling lines one at a time moved words between lines the moment a re-layout replaced
//! the file's pixels (entering edit mode). Measured on the Photoshop-authored corpus
//! (`text/paragraph-box-left.psd` and its centred and right-aligned siblings), its breaks are
//! close to the ones with the least summed square of the space left at the end of each line but
//! the last; compared with the reference at 22 box widths, a power of 1.5 with a term for uneven
//! neighbouring lines comes closer ([`SLACK_POWER`], [`EVENNESS_WEIGHT`]). A line may also run a
//! little past the box when its word spaces can tighten enough to fit it ([`SPACE_SHRINK`]), at a
//! much higher cost than space left ([`OVERRUN_WEIGHT`]); placing the line tightens them.
//!
//! Each line here breaks only where parley's own line breaker may: after a space, after a hyphen,
//! slash or dash, at a zero-width space, between emoji and so on (the opportunities are read
//! off parley itself). A hard line (text up to an explicit line break) falls back to parley's
//! greedy breaking when a word is wider than the line (which then breaks inside the word), when
//! its best plan needs more lines than greedy breaking does, or when planning it would take too
//! long; the other hard lines of the paragraph are still planned. One allowance of search steps
//! serves all the paragraphs of a layer's layout: once it is spent, the hard lines and paragraphs
//! after break greedily, as with the single-line composer. The whole paragraph keeps
//! greedy breaking for right-to-left text, for text in a script that breaks between characters
//! without spaces (CJK ideographs, kana, Bopomofo and Yi with their punctuation and full-width
//! forms, Thai, Lao, Khmer and Myanmar), and when the replayed breaks don't come out as planned.
//! The caller keeps paragraphs with tabs on greedy breaking too, and justified paragraphs whose
//! desired or minimum word, letter or glyph spacing is not a new paragraph's: they break by their own
//! minimum instead (`limits`).

use std::collections::HashSet;
use std::ops::Range;

use parley::{BreakReason, Layout, PositionedLayoutItem, YieldData};

use super::RunBrush;

/// Slack on each planned line's width, so the greedy breaker the plan is replayed through keeps
/// the planned last word on the line despite rounding in its running advance.
const FIT_SLACK: f32 = 0.05;

/// The most candidate lines one hard line may have: each takes room in the search's table.
const PLAN_LINE_LIMIT: usize = PLAN_STEP_LIMIT / 10;

/// The most candidate pairs the search weighs for one layer's layout (all its paragraphs and their
/// hard lines together); a hard line that would take it past this, with so many words per line or
/// after the hard lines and paragraphs before it spent it, is broken greedily instead.
const PLAN_STEP_LIMIT: usize = 10_000_000;

/// How far a line's word spaces may tighten, as a fraction of their width, so that a line a little
/// wider than the box still takes its last word. Measured: in a monospace box 29 characters wide,
/// the reference sets the 30 characters of "Every morning the baker opened" on one line, its four
/// word spaces a quarter narrower.
pub(super) const SPACE_SHRINK: f64 = 0.25;

/// The power the space left on a line is raised to in its cost. Fitted to the reference's breaks
/// in monospace box text at 22 box widths, measured by a maintainer: with this power, [`OVERRUN_WEIGHT`]
/// and [`EVENNESS_WEIGHT`] the plan matches 18 of them (the plain sum of squares matched 16). A
/// fit to measurements, not the reference's known rule.
const SLACK_POWER: f64 = 1.5;

/// How much more a line that runs past the box costs than one that leaves the same space free:
/// the reference tightens word spaces only when that spares much more space left elsewhere.
const OVERRUN_WEIGHT: f64 = 30.0;

/// The share of a line's cost charged for the difference in space left between it and the next
/// line, when neither is the last: the reference prefers neighbouring lines of even length.
const EVENNESS_WEIGHT: f64 = 0.25;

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
    /// Summed advance of the word spaces after the hard line's first ink (not those of a list
    /// marker), up to each candidate start.
    start_spaces: Vec<f64>,
    /// The same up to each `content_end_x` (the spaces that end the line not counted).
    content_end_spaces: Vec<f64>,
}

/// One planned line: where it starts, its width with the indent (content only), and the advance of
/// the first space after it.
struct PlannedLine {
    start: usize,
    width: f64,
    trail: f64,
}

/// Breaks `layout` (laid out from `text`) into lines of at most `avail` px (the first line
/// `indent` px shorter, as parley indents it; a line may run past by `shrink` of its word spaces'
/// width, see [`SPACE_SHRINK`]; `marker` is the list marker's bytes of `text`, after the direction
/// mark: what comes before it is no ink, and the spaces before its end are not counted, as they
/// don't tighten), choosing the breaks for each hard line together
/// (see the module docs). Falls back to greedy breaking where the plan can't apply. `steps` is the
/// count of search steps the layout has spent so far, in this and the paragraphs before it: what
/// this one spends leaves less for the next, and once [`PLAN_STEP_LIMIT`] is reached the paragraph
/// breaks greedily.
pub(super) fn break_every_line(layout: &mut Layout<RunBrush>, text: &str, avail: f32, indent: f32, shrink: f64, marker: Range<usize>, steps: &mut usize) {
    if *steps >= PLAN_STEP_LIMIT {
        layout.break_all_lines(Some(avail));
        return;
    }
    // Breaking at no width at all gives a line per break opportunity: parley breaks before a
    // cluster at a regular opportunity (inside a word, only at an emergency one), and after a
    // space it hangs.
    layout.break_all_lines(Some(0.0));
    let opportunities = opportunities(layout);
    layout.break_all_lines(None);
    let Some(hard) = hard_lines(layout, text, &opportunities, marker.start, marker.end) else {
        layout.break_all_lines(Some(avail));
        return;
    };
    // One allowance for the whole layout: what planning one hard line spends leaves less for the
    // next, which breaks greedily once it is gone.
    let plans: Vec<Option<Vec<PlannedLine>>> =
        hard.iter().enumerate().map(|(n, h)| plan(h, avail.into(), if n == 0 { indent.into() } else { 0.0 }, shrink, steps)).collect();
    replay(layout, avail, &plans);
    // In text order, so each hard line finds its own by search.
    let line_starts: Vec<usize> = layout.lines().map(|l| l.text_range().start).collect();
    let ok = hard.iter().zip(&plans).all(|(h, plan)| {
        let Some(plan) = plan else { return true };
        let want = plan.iter().map(|l| skip_spaces(text, l.start, h.end));
        // A hard line's lines start before its end, except the empty line after a paragraph that
        // ends with a forced line break, which starts at its end.
        let from = line_starts.partition_point(|&s| s < h.starts[0]);
        let to = line_starts.partition_point(|&s| s < h.end || (h.starts[0] == h.end && s == h.end));
        let got = line_starts.get(from..to).unwrap_or_default().iter().map(|&s| skip_spaces(text, s, h.end));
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
fn hard_lines(layout: &Layout<RunBrush>, text: &str, opportunities: &[usize], prefix: usize, lead: usize) -> Option<Vec<HardLine>> {
    let mut out = Vec::new();
    for line in layout.lines() {
        let range = line.text_range();
        let mut h = HardLine {
            starts: vec![range.start],
            end: range.end,
            start_x: vec![0.0],
            content_end_x: Vec::new(),
            trail: Vec::new(),
            start_spaces: vec![0.0],
            content_end_spaces: Vec::new(),
        };
        let (mut x, mut content_x, mut trail) = (0.0f64, 0.0f64, 0.0f64);
        // Word spaces after the first ink, in all and up to the last ink.
        let (mut spaces, mut content_spaces) = (0.0f64, 0.0f64);
        let (mut after_space, mut seen_content, mut seen_ink) = (false, false, false);
        // A run comes as one glyph run per style (a colour change splits it), and each of them
        // hands back the whole run: visit every run once.
        let mut seen: HashSet<usize> = HashSet::new();
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(gr) = item else { return None };
            let run = gr.run();
            if !seen.insert(run.index()) {
                continue;
            }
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
                    h.start_spaces.push(spaces);
                    h.content_end_spaces.push(content_spaces);
                }
                let advance = f64::from(c.advance());
                x += advance;
                if !space && !hard_break {
                    content_x = x;
                    content_spaces = spaces;
                    trail = 0.0;
                    seen_content = true;
                } else if space && !after_space {
                    trail = advance;
                }
                // Placement tightens the spaces between the line's first and last ink, the
                // direction mark (before `prefix`) and a no-break space not ink, and leaves those
                // of the list marker (before `lead`) alone: only those spaces are room.
                if !c.is_space_or_nbsp() && !hard_break && start >= prefix {
                    seen_ink = true;
                }
                if space && seen_ink && start >= lead {
                    spaces += advance;
                }
                after_space = space;
            }
        }
        h.content_end_x.push(content_x);
        h.trail.push(trail);
        h.content_end_spaces.push(content_spaces);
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

/// The lines of `h` as planned: the least summed cost of the space left on each line but the
/// last ([`line_cost`]), plus a share of the cost of the difference in space left between
/// neighbouring lines but the last ([`EVENNESS_WEIGHT`]). A line may run past the line width by as
/// much as its word spaces can tighten (that fraction of their width, `shrink_by`); the overrun
/// costs [`OVERRUN_WEIGHT`] times as much as the same space left, on the last line too. `None`
/// (greedy breaking) when a word is wider than the line, when the best plan takes more lines than
/// greedy breaking does, or when the search would take too long (`steps`, the layout's count of
/// candidate pairs weighed so far, passes [`PLAN_STEP_LIMIT`]).
fn plan(h: &HardLine, avail: f64, first_indent: f64, shrink_by: f64, steps: &mut usize) -> Option<Vec<PlannedLine>> {
    let n = h.starts.len();
    // A hard line that fits its first line leaves no break to choose (and the search below would
    // try every pair of candidates for it).
    let whole = h.content_end_x[n - 1];
    if whole <= avail - first_indent {
        return Some(vec![PlannedLine { start: h.starts[0], width: whole + first_indent, trail: h.trail[n - 1] }]);
    }
    let limit_of = |i: usize| if i == 0 { avail - first_indent } else { avail };
    let width_of = |i: usize, j: usize| h.content_end_x[j - 1] - h.start_x[i];
    // The candidates that may end a line starting at i: `i + 1..ends[i]`.
    let mut ends = vec![0usize; n];
    let mut scanned = 0usize;
    for (i, end) in ends.iter_mut().enumerate() {
        let limit = limit_of(i);
        let mut j = i + 1;
        while j <= n {
            scanned += 1;
            *steps += 1;
            if scanned > PLAN_LINE_LIMIT || *steps > PLAN_STEP_LIMIT {
                return None;
            }
            let shrink = (h.content_end_spaces[j - 1] - h.start_spaces[i]) * shrink_by;
            if width_of(i, j) - shrink > limit + f64::from(FIT_SLACK) {
                // Lines only get wider from here (a space shrinks by less than it adds).
                break;
            }
            j += 1;
        }
        *end = j;
    }
    // best[i][j - i - 1]: (cost, next break) of setting the text from candidate i on when the line
    // from i ends at j; the next break is n after the last line.
    let mut best: Vec<Vec<Option<(f64, usize)>>> = ends.iter().enumerate().map(|(i, &e)| vec![None; e - i - 1]).collect();
    for i in (0..n).rev() {
        let limit = limit_of(i);
        for j in i + 1..ends[i] {
            let left = limit - width_of(i, j);
            let pick = if j == n {
                Some((if left >= 0.0 { 0.0 } else { line_cost(left) }, n))
            } else {
                let own = line_cost(left);
                let mut pick: Option<(f64, usize)> = None;
                for k in j + 1..ends[j] {
                    *steps += 1;
                    if *steps > PLAN_STEP_LIMIT {
                        return None;
                    }
                    let Some((rest, _)) = best[j][k - j - 1] else { continue };
                    let even = if k == n { 0.0 } else { EVENNESS_WEIGHT * (left - (avail - width_of(j, k))).abs().powf(SLACK_POWER) };
                    let cost = own + even + rest;
                    if pick.is_none_or(|(c, _)| cost < c) {
                        pick = Some((cost, k));
                    }
                }
                pick
            };
            best[i][j - i - 1] = pick;
        }
    }
    // The lines greedy breaking would set: each takes as many candidates as fit.
    let mut greedy = 0usize;
    let mut i = 0;
    while i < n {
        let limit = limit_of(i);
        let mut j = i + 1;
        while j <= n && width_of(i, j) <= limit {
            j += 1;
        }
        // `j - 1` is the last candidate that fit.
        i = (j - 1).max(i + 1);
        greedy += 1;
    }
    let mut first: Option<(f64, usize)> = None;
    for j in 1..ends[0] {
        if let Some((c, _)) = best[0][j - 1]
            && first.is_none_or(|(b, _)| c < b)
        {
            first = Some((c, j));
        }
    }
    let (_, mut j) = first?;
    let mut lines = Vec::new();
    let mut i = 0;
    while i < n {
        let (_, k) = best[i][j - i - 1]?;
        lines.push(PlannedLine { start: h.starts[i], width: width_of(i, j) + if i == 0 { first_indent } else { 0.0 }, trail: h.trail[j - 1] });
        i = j;
        j = k;
    }
    (lines.len() <= greedy).then_some(lines)
}

/// The cost of a line that leaves `left` px of the line width free (negative when it runs past).
fn line_cost(left: f64) -> f64 {
    if left >= 0.0 { left.powf(SLACK_POWER) } else { OVERRUN_WEIGHT * (-left).powf(SLACK_POWER) }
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
            // A line that runs past `avail` (its word spaces tighten when it is placed) gets its own
            // width either way.
            let width = if n + 1 == plan.len() { avail.max(line.width as f32 + FIT_SLACK) } else { (line.width + line.trail) as f32 + FIT_SLACK };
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
    use parley::Layout;

    use super::{HardLine, PLAN_STEP_LIMIT, RunBrush, SPACE_SHRINK, break_every_line, breaks_without_space, hard_lines, opportunities, plan};

    const TEXT: &str = "Typography is the craft of arranging type to make written language legible, readable and appealing when displayed. Justification, hyphenation and leading shape the texture of a paragraph.";

    /// `text` shaped in 14 px Inter, its lines not broken yet.
    fn shaped(text: &str) -> Layout<RunBrush> {
        let mut fonts = crate::fonts::FontDb::new();
        let mut lcx = parley::LayoutContext::<RunBrush>::new();
        let mut b = lcx.ranged_builder(&mut fonts.fcx, text, 1.0, false);
        b.push_default(parley::StyleProperty::FontFamily(parley::FontFamily::named("Inter")));
        b.push_default(parley::StyleProperty::FontSize(14.0));
        b.build(text)
    }

    /// Where each line of `layout` starts.
    fn line_starts(layout: &Layout<RunBrush>) -> Vec<usize> {
        layout.lines().map(|l| l.text_range().start).collect()
    }

    /// The search allowance is one for the whole layout: a paragraph broken after others spent
    /// some of it plans with what is left, and one broken after it is spent breaks line by line,
    /// as without the every-line composer.
    #[test]
    fn the_search_allowance_is_shared_by_the_paragraphs_of_a_layout() {
        let avail = 260.0;
        let mut greedy = shaped(TEXT);
        greedy.break_all_lines(Some(avail));
        let greedy = line_starts(&greedy);
        let mut steps = 0;
        let mut first = shaped(TEXT);
        break_every_line(&mut first, TEXT, avail, 0.0, SPACE_SHRINK, 0..0, &mut steps);
        let planned = line_starts(&first);
        assert_ne!(planned, greedy, "the text needs planned breaks");
        assert!(steps > 0, "planning the paragraph spent nothing of the layout's allowance");
        let spent = steps;
        let mut second = shaped(TEXT);
        break_every_line(&mut second, TEXT, avail, 0.0, SPACE_SHRINK, 0..0, &mut steps);
        assert_eq!(line_starts(&second), planned, "a paragraph within what was left lost its planned breaks");
        assert_eq!(steps, 2 * spent, "the second paragraph did not add to the layout's count");
        let mut gone = PLAN_STEP_LIMIT;
        let mut late = shaped(TEXT);
        break_every_line(&mut late, TEXT, avail, 0.0, SPACE_SHRINK, 0..0, &mut gone);
        assert_eq!(line_starts(&late), greedy, "a paragraph after the allowance was spent did not break line by line");
        assert_eq!(gone, PLAN_STEP_LIMIT, "a paragraph after the allowance was spent still searched");
    }

    /// A no-break space before the paragraph's first visible character is no ink, as placement
    /// counts it: the spaces after it lead up to the text and don't tighten, so they are no room.
    #[test]
    fn spaces_after_a_leading_no_break_space_are_no_room() {
        let room = |text: &str| {
            let mut layout = shaped(text);
            layout.break_all_lines(Some(0.0));
            let opportunities = opportunities(&layout);
            layout.break_all_lines(None);
            let hard = hard_lines(&layout, text, &opportunities, 0, 0).expect("Latin text is planned");
            hard.iter().map(|h| h.content_end_spaces.last().copied().unwrap_or_default()).sum::<f64>()
        };
        let plain = room("alpha beta gamma");
        assert!(plain > 0.0, "the word spaces have no advance");
        let led = room("\u{A0}  alpha beta gamma");
        assert!((led - plain).abs() < 1e-3, "the spaces after a leading no-break space counted as room: {led} against {plain}");
        // After a visible character they are word spaces.
        assert!(room("x  alpha beta gamma") > plain + 1.0);
    }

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

    /// Running past the box costs much more than leaving the same space free: a line one px over
    /// gives its last word up when that leaves 8 px free on the line, which the sum of squares
    /// would not do, yet keeps it when it runs over by a fifth of that.
    #[test]
    fn an_overrun_costs_more_than_the_same_space_left() {
        // Three words in a 100 px line, 4 px spaces after the first two.
        let words = |last_end: f64| HardLine {
            starts: vec![0, 1, 2],
            end: 3,
            start_x: vec![0.0, 50.0, 96.0],
            content_end_x: vec![46.0, 92.0, last_end],
            trail: vec![4.0, 4.0, 0.0],
            start_spaces: vec![0.0, 4.0, 8.0],
            content_end_spaces: vec![0.0, 4.0, 8.0],
        };
        let count = |h: &HardLine| plan(h, 100.0, 0.0, SPACE_SHRINK, &mut 0).map(|lines| lines.len());
        assert_eq!(count(&words(101.0)), Some(2), "a line 1 px over the box kept its last word");
        assert_eq!(count(&words(100.2)), Some(1), "a line 0.2 px over the box lost its last word");
    }

    /// An overrun costs far more than the same space left, so a line is tightened only where that
    /// clearly evens out the others: five words of 30 px with 20 px spaces in a box 120 px wide
    /// could set three words on the first line (10 px over, spaces tightened), but two lines of two
    /// words leave less cost than that overrun, though they leave more room.
    #[test]
    fn an_overrun_costs_more_than_the_space_left() {
        let words = 5;
        let h = HardLine {
            starts: (0..words).collect(),
            end: words,
            start_x: (0..words).map(|k| k as f64 * 50.0).collect(),
            content_end_x: (0..words).map(|k| k as f64 * 50.0 + 30.0).collect(),
            trail: (0..words).map(|k| if k + 1 < words { 20.0 } else { 0.0 }).collect(),
            start_spaces: (0..words).map(|k| k as f64 * 20.0).collect(),
            content_end_spaces: (0..words).map(|k| k as f64 * 20.0).collect(),
        };
        let lines = plan(&h, 120.0, 0.0, SPACE_SHRINK, &mut 0).expect("the five words are planned");
        assert_eq!(lines.iter().map(|l| l.start).collect::<Vec<_>>(), [0, 2, 4], "a line took an overrun that cost more than the space it saved");
        // Without the allowance the same breaks come out: nothing runs over.
        let none = plan(&h, 120.0, 0.0, 0.0, &mut 0).expect("planned");
        assert_eq!(none.iter().map(|l| l.start).collect::<Vec<_>>(), [0, 2, 4]);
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
            start_spaces: vec![0.0; words],
            content_end_spaces: vec![0.0; words],
        };
        assert!(plan(&h, 250.0, 0.0, SPACE_SHRINK, &mut 0).is_none());
        // A few words with the same shape are planned.
        let few = HardLine {
            starts: vec![0, 1, 2],
            end: 3,
            start_x: vec![0.0, 100.0, 200.0],
            content_end_x: vec![90.0, 190.0, 290.0],
            trail: vec![0.0; 3],
            start_spaces: vec![0.0; 3],
            content_end_spaces: vec![0.0; 3],
        };
        assert_eq!(plan(&few, 250.0, 0.0, SPACE_SHRINK, &mut 0).map(|lines| lines.len()), Some(2));
    }

    /// The search budget is one for the whole paragraph: hard lines planned before a hard line
    /// leave it less, and once it is spent the hard line breaks greedily.
    #[test]
    fn the_search_budget_is_shared_by_the_hard_lines_of_a_paragraph() {
        let few = HardLine {
            starts: vec![0, 1, 2],
            end: 3,
            start_x: vec![0.0, 100.0, 200.0],
            content_end_x: vec![90.0, 190.0, 290.0],
            trail: vec![0.0; 3],
            start_spaces: vec![0.0; 3],
            content_end_spaces: vec![0.0; 3],
        };
        let mut spent = 0;
        assert!(plan(&few, 250.0, 0.0, SPACE_SHRINK, &mut spent).is_some());
        assert!(spent > 0, "planning a hard line spent nothing of the paragraph's budget");
        let first = spent;
        assert!(plan(&few, 250.0, 0.0, SPACE_SHRINK, &mut spent).is_some(), "a hard line within what was left was refused");
        assert_eq!(spent, 2 * first, "the second hard line did not add to the count");
        let mut gone = PLAN_STEP_LIMIT;
        assert!(plan(&few, 250.0, 0.0, SPACE_SHRINK, &mut gone).is_none(), "a hard line planned with the budget spent");
    }
}
