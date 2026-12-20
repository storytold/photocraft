//! Digit style: the digits a style's 0–9 are drawn with (Western, Arabic-Indic, Persian, or an
//! Indic script's). The layer's text keeps the digits as typed; only the shaped paragraph text
//! changes.

use photocraft_doc::TextLayer;
use photocraft_doc::text::Digits;

/// The Indic blocks U+0900–U+0D7F are 128 code points each, with their digits at +0x66.
const INDIC_FIRST: u32 = 0x0900;
const INDIC_END: u32 = 0x0D80;
const DIGITS_AT: u32 = 0x66;

/// Arabic-Indic digits (U+0660–U+0669) and Extended Arabic-Indic digits (U+06F0–U+06F9), the
/// Persian and Urdu forms.
const ARABIC_INDIC_ZERO: u32 = 0x0660;
const PERSIAN_ZERO: u32 = 0x06F0;

/// The block start of an Indic script's digits, for a style naming one.
fn block_of(d: Digits) -> Option<u32> {
    Some(match d {
        Digits::Devanagari => 0x0900,
        Digits::Bengali => 0x0980,
        Digits::Gurmukhi => 0x0A00,
        Digits::Gujarati => 0x0A80,
        Digits::Odia => 0x0B00,
        Digits::Tamil => 0x0B80,
        Digits::Telugu => 0x0C00,
        Digits::Kannada => 0x0C80,
        Digits::Malayalam => 0x0D00,
        Digits::AsTyped | Digits::Western | Digits::Contextual | Digits::ArabicIndic | Digits::Persian => return None,
    })
}

/// The value 0–9 of an Arabic-Indic or Extended Arabic-Indic digit.
fn arabic_digit_value(ch: char) -> Option<u32> {
    let c = ch as u32;
    [ARABIC_INDIC_ZERO, PERSIAN_ZERO].into_iter().find(|zero| (*zero..*zero + 10).contains(&c)).map(|zero| c - zero)
}

/// The value 0–9 of a Western, Arabic-script or Indic digit.
fn digit_value(ch: char) -> Option<u32> {
    let c = ch as u32;
    if ch.is_ascii_digit() {
        return Some(c - '0' as u32);
    }
    if let Some(v) = arabic_digit_value(ch) {
        return Some(v);
    }
    let off = c.checked_sub(INDIC_FIRST)? % 0x80;
    ((INDIC_FIRST..INDIC_END).contains(&c) && (DIGITS_AT..DIGITS_AT + 10).contains(&off)).then(|| off - DIGITS_AT)
}

/// For a letter, `Some` of its Indic block (`None` inside for any other script's letter); `None`
/// for a non-letter (digit, punctuation, space), which leaves the context as it is.
fn letter_block(ch: char) -> Option<Option<u32>> {
    if !ch.is_alphabetic() {
        return None;
    }
    let c = ch as u32;
    if (0xA8E0..0xA900).contains(&c) {
        // Devanagari Extended.
        return Some(Some(0x0900));
    }
    Some((INDIC_FIRST..INDIC_END).contains(&c).then_some(c & !0x7F))
}

/// Whether the first strong character of `text` is right-to-left, as the bidi algorithm finds a
/// paragraph's direction in the typed text: a right-to-left mark or Arabic letter mark, or a
/// letter of a right-to-left script (Hebrew, Arabic and their neighbours), before any
/// left-to-right mark or other letter. Text inside directional isolates does not count. Digits
/// drawn in an Indic script are left-to-right letters to it, so a paragraph that opens with them
/// takes its direction from the typed text instead.
pub(crate) fn starts_rtl(text: &str) -> bool {
    let mut isolates = 0u32;
    for ch in text.chars() {
        match ch {
            // LRI, RLI, FSI ... PDI.
            '\u{2066}'..='\u{2068}' => isolates = isolates.saturating_add(1),
            '\u{2069}' => isolates = isolates.saturating_sub(1),
            _ if isolates > 0 => {}
            '\u{200E}' => return false,
            '\u{200F}' | '\u{061C}' => return true,
            // Right-to-left punctuation and signs (Hebrew maqaf, Arabic question mark, …) are
            // strong right-to-left characters although they are no letters.
            '\u{5BE}'
            | '\u{5C0}'
            | '\u{5C3}'
            | '\u{5C6}'
            | '\u{608}'
            | '\u{60B}'
            | '\u{60D}'
            | '\u{61B}'
            | '\u{61F}'
            | '\u{66D}'
            | '\u{6D4}'
            | '\u{70F}'
            | '\u{700}'..='\u{70D}'
            | '\u{830}'..='\u{83E}' => return true,
            c if c.is_alphabetic() => {
                let c = c as u32;
                return (0x0590..0x0900).contains(&c)
                    || (0xFB1D..0xFE00).contains(&c)
                    || (0xFE70..0xFF00).contains(&c)
                    || (0x10800..0x11000).contains(&c)
                    || (0x1E800..0x1F000).contains(&c);
            }
            _ => {}
        }
    }
    false
}

/// The last letter's script, followed through a paragraph for [`Digits::Contextual`].
#[derive(Clone, Copy, Default)]
pub(crate) struct Context(Option<u32>);

impl Context {
    /// Notes `ch` (as typed), which may be a letter that sets the context.
    pub(crate) fn see(&mut self, ch: char) {
        if let Some(block) = letter_block(ch) {
            self.0 = block;
        }
    }
}

/// `ch` as style `d` draws it after the letters `ctx` has seen.
pub(crate) fn styled(ch: char, d: Digits, ctx: Context) -> char {
    if d == Digits::AsTyped {
        return ch;
    }
    let Some(v) = digit_value(ch) else {
        return ch;
    };
    let zero = match d {
        Digits::Western => '0' as u32,
        Digits::ArabicIndic => ARABIC_INDIC_ZERO,
        Digits::Persian => PERSIAN_ZERO,
        Digits::Contextual => match ctx.0 {
            Some(b) => b + DIGITS_AT,
            // Without an Indic letter before them, Arabic-script digits stay as typed: the
            // context cannot tell Arabic from Persian or Urdu text.
            None if arabic_digit_value(ch).is_some() => return ch,
            None => '0' as u32,
        },
        _ => block_of(d).map_or('0' as u32, |b| b + DIGITS_AT),
    };
    char::from_u32(zero + v).unwrap_or(ch)
}

/// The layer's text with its digits as its runs' digit styles draw them (the context starting over
/// at each `\n` or `\r`, as layout's paragraphs do), or `None` when no run restyles digits. For
/// checks on the drawn characters, such as which served fallback a layer needs; text offsets are
/// not kept.
pub fn restyled_digits_text(t: &TextLayer) -> Option<String> {
    let runs = t.char_runs();
    if runs.iter().all(|r| r.style.digits == Digits::AsTyped) {
        return None;
    }
    let mut out = String::with_capacity(t.text.len());
    let mut ctx = Context::default();
    let mut start = 0;
    for run in &runs {
        let end = (start + run.len).min(t.text.len());
        for ch in t.text[start..end].chars() {
            if matches!(ch, '\n' | '\r') {
                ctx = Context::default();
                out.push(ch);
                continue;
            }
            out.push(styled(ch, run.style.digits, ctx));
            ctx.see(ch);
        }
        start = end;
    }
    Some(out)
}
