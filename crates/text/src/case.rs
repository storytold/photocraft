//! All caps: the uppercase that all caps and synthetic small caps draw a character with. The
//! layer's text keeps the characters as typed; only the shaped paragraph text changes.

use std::char::ToUppercase;
use std::iter::Once;

/// The characters drawn for one typed character.
#[derive(Clone)]
pub(crate) enum Upper {
    /// One character, of any UTF-8 length: layout maps the offsets after it.
    One(Once<char>),
    /// Several characters of the typed character's UTF-8 length (`ß` → `SS`).
    Expanded(ToUppercase),
}

impl Iterator for Upper {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        match self {
            Self::One(ch) => ch.next(),
            Self::Expanded(chars) => chars.next(),
        }
    }
}

/// Whether BCP-47 `language` is Turkish or Azerbaijani, where `i` uppercases to `İ` (Unicode's
/// SpecialCasing.txt).
fn dotted_capital_i(language: Option<&str>) -> bool {
    let primary = language.and_then(|tag| tag.split(['-', '_']).next()).unwrap_or("");
    primary.eq_ignore_ascii_case("tr") || primary.eq_ignore_ascii_case("az")
}

/// The uppercase of `ch` in `language`, or `None` to draw `ch` as typed: an expansion to several
/// characters of another UTF-8 length (`ŉ` → `ʼN`) would leave text offsets inside a character.
pub(crate) fn upper(ch: char, language: Option<&str>) -> Option<Upper> {
    if ch == 'i' && dotted_capital_i(language) {
        return Some(Upper::One(std::iter::once('İ')));
    }
    let mut chars = ch.to_uppercase();
    let first = chars.next()?;
    if chars.next().is_none() {
        return Some(Upper::One(std::iter::once(first)));
    }
    let expanded = ch.to_uppercase();
    (expanded.clone().map(char::len_utf8).sum::<usize>() == ch.len_utf8()).then_some(Upper::Expanded(expanded))
}
