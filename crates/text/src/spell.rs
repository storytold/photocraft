//! Spelling checker for Edit › Check Spelling.
//!
//! The dictionary is SCOWL size 50 (American English, ~72k words; see
//! `assets/dict/LICENSE-SCOWL.txt`), gzip-compressed into the binary and decoded on first use.
//! Words are grouped by SCOWL level (10 = most common … 50), which ranks suggestions.
//!
//! Case rules follow common spell checkers: a lowercase dictionary word may be written
//! capitalised or in all caps; a capitalised entry (proper noun) must keep its capital. Trailing
//! possessive `'s` is ignored, typographic apostrophes count as `'`, and tokens containing digits
//! are skipped. Decomposed accents (`cafe\u{301}` for `café`, as macOS text often arrives) are
//! composed before lookup, so they check exactly like the precomposed spelling.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::{Arc, OnceLock};

use unicode_normalization::UnicodeNormalization;

static WORDS_GZ: &[u8] = include_bytes!("../../../assets/dict/en_US-scowl-50.txt.gz");

/// A character language with a bundled spelling dictionary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    German,
}

impl Language {
    /// Untagged text uses American English; unsupported or malformed tags are not checked.
    pub fn from_tag(tag: Option<&str>) -> Option<Self> {
        let Some(tag) = tag else { return Some(Self::English) };
        if tag.len() > 255 || !tag.is_ascii() {
            return None;
        }
        let parts: Vec<&str> = tag.split('-').collect();
        let primary = parts[0];
        let language = if primary.eq_ignore_ascii_case("en") {
            Self::English
        } else if primary.eq_ignore_ascii_case("de") {
            Self::German
        } else {
            return None;
        };
        if parts.iter().any(|p| p.is_empty() || p.len() > 8 || !p.bytes().all(|b| b.is_ascii_alphanumeric())) {
            return None;
        }
        let alpha = |p: &str| p.bytes().all(|b| b.is_ascii_alphabetic());
        let mut i = 1;
        while i <= 3 && parts.get(i).is_some_and(|p| p.len() == 3 && alpha(p)) {
            i += 1;
        }
        // Optional script and region, then variants, extensions and private-use subtags.
        if parts.get(i).is_some_and(|p| p.len() == 4 && alpha(p)) {
            i += 1;
        }
        if parts.get(i).is_some_and(|p| (p.len() == 2 && alpha(p)) || (p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit()))) {
            i += 1;
        }
        let variants = i;
        while let Some(p) = parts.get(i).filter(|p| p.len() >= 5 || (p.len() == 4 && p.as_bytes()[0].is_ascii_digit())) {
            if parts[variants..i].iter().any(|v| v.eq_ignore_ascii_case(p)) {
                return None;
            }
            i += 1;
        }
        let mut extensions = 0u64;
        while i < parts.len() {
            let p = parts[i];
            if p.len() != 1 {
                return None;
            }
            let key = p.as_bytes()[0].to_ascii_lowercase();
            i += 1;
            if key == b'x' {
                return (i < parts.len()).then_some(language);
            }
            let bit = if key.is_ascii_digit() { key - b'0' } else { key - b'a' + 10 };
            if extensions & (1u64 << bit) != 0 {
                return None;
            }
            extensions |= 1u64 << bit;
            let start = i;
            while parts.get(i).is_some_and(|p| p.len() >= 2) {
                i += 1;
            }
            if i == start {
                return None;
            }
        }
        Some(language)
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::English => "en-US",
            Self::German => "de",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::English => "English: USA",
            Self::German => "German: 2006 Reform",
        }
    }

    pub fn dictionary(self) -> &'static Dictionary {
        match self {
            Self::English => Dictionary::english(),
            Self::German => Dictionary::german(),
        }
    }
}

/// A whole-word misspelling and the dictionary used for its suggestions.
pub struct LocalizedMisspelling {
    pub misspelling: Misspelling,
    pub language: Language,
    pub suggestions: Vec<String>,
}

/// Words a check leaves out besides the dictionary's own rules. Spell check as you type (#8204)
/// skips both; Check Spelling skips neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skip {
    /// Words of two or more letters that are all capitals: acronyms and headlines.
    pub all_caps: bool,
    /// Words inside a URL or an e-mail address.
    pub urls: bool,
}

/// Checks whole words using the language of their first character. Style boundaries never
/// split a word; normalized character runs and returned ranges both use UTF-8 byte offsets.
pub fn misspellings_for_layer(layer: &photocraft_doc::TextLayer, user: &HashSet<String>, max: usize) -> Vec<LocalizedMisspelling> {
    misspellings_for_layer_with(layer, user, max, Skip::default())
}

/// [`misspellings_for_layer`] without the words `skip` leaves out.
pub fn misspellings_for_layer_with(layer: &photocraft_doc::TextLayer, user: &HashSet<String>, max: usize, skip: Skip) -> Vec<LocalizedMisspelling> {
    let user = user_index(user);
    let mut out = Vec::new();
    for (a, b, tag) in examined_words(layer, skip) {
        let Some(language) = Language::from_tag(tag.as_deref()) else { continue };
        let word = &layer.text[a..b];
        let dictionary = language.dictionary();
        if !dictionary.check_indexed(word, &user) {
            out.push(LocalizedMisspelling {
                misspelling: Misspelling { start: a, end: b, word: word.to_string() },
                language,
                suggestions: dictionary.suggest(word, max),
            });
        }
    }
    out
}

/// The language tags of `layer`'s words that no bundled dictionary checks, each once, in text
/// order. Their words are never reported as misspelled. Only words a check with `skip` would
/// examine count: numbers, and the words `skip` leaves out, do not name their language. An empty
/// tag names no language and is not listed.
pub fn unchecked_languages(layer: &photocraft_doc::TextLayer, skip: Skip) -> Vec<String> {
    unchecked_languages_within(layer, skip, 0..layer.text.len())
}

/// [`unchecked_languages`] for the words that overlap the byte range `within` only, the same
/// words a check limited to that range reports misspellings for.
pub fn unchecked_languages_within(layer: &photocraft_doc::TextLayer, skip: Skip, within: std::ops::Range<usize>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (a, b, tag) in examined_words(layer, skip) {
        if b <= within.start || a >= within.end {
            continue;
        }
        if Language::from_tag(tag.as_deref()).is_none()
            && let Some(tag) = tag
            && !tag.trim().is_empty()
            && !out.contains(&tag)
        {
            out.push(tag);
        }
    }
    out
}

/// The words of `layer` (byte ranges) with the language tag of the run their first character is in,
/// less the words a check examines nowhere: those `skip` leaves out and those every dictionary
/// accepts (digits, no letters).
fn examined_words(layer: &photocraft_doc::TextLayer, skip: Skip) -> Vec<(usize, usize, Option<String>)> {
    let links = if skip.urls { link_spans(&layer.text) } else { Vec::new() };
    // Words and link spans are both in text order, so one cursor over the links serves every word.
    let mut link = 0;
    let mut out = Vec::new();
    for (a, b, tag) in words_with_language(layer) {
        let word = &layer.text[a..b];
        while link < links.len() && links[link].1 < b {
            link += 1;
        }
        let in_link = links.get(link).is_some_and(|&(s, e)| s <= a && b <= e);
        if in_link || (skip.all_caps && all_caps(word)) || is_exempt(stem(&normalize(word))) {
            continue;
        }
        out.push((a, b, tag));
    }
    out
}

/// The words of `layer` (byte ranges) with the language tag of the run their first character is in.
fn words_with_language(layer: &photocraft_doc::TextLayer) -> Vec<(usize, usize, Option<String>)> {
    let runs = layer.char_runs();
    let mut run = 0;
    let mut end = runs.first().map_or(usize::MAX, |r| r.len);
    let mut out = Vec::new();
    for (a, b) in words(&layer.text) {
        while a >= end && run + 1 < runs.len() {
            run += 1;
            end += runs[run].len;
        }
        out.push((a, b, runs.get(run).and_then(|r| r.style.language.clone())));
    }
    out
}

/// Whether every letter of `word` is a capital, with at least two letters ("NASA", "SALE", not "I").
fn all_caps(word: &str) -> bool {
    let mut letters = 0;
    for c in word.chars().filter(|c| c.is_alphabetic()) {
        if !c.is_uppercase() {
            return false;
        }
        letters += 1;
    }
    letters >= 2
}

/// Byte ranges of the URLs and e-mail addresses in `text`, in text order: in each whitespace-separated
/// token, the parts [`links_in`] finds.
fn link_spans(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                out.extend(links_in(&text[s..i]).into_iter().map(|(a, b)| (s + a, s + b)));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    out
}

/// The opening brackets and quotes a link may sit in.
const OPENERS: [char; 7] = ['(', '[', '<', '"', '\'', '\u{201C}', '\u{2018}'];

/// The byte ranges of the links in `token`, in order: the token after its opening brackets and quotes
/// when it starts with a URL scheme (`https://`, `mailto:`) or `www.`, up to the bracket or quote that
/// closes the innermost of them (so the `teh` of `<https://example.org>,teh` is still a word), and then
/// the links in what follows that (so the address of `<https://example.org>,name@example.org` is left
/// out too); otherwise every e-mail address in it (a local part, an `@` and a dotted domain), without
/// the words joined to them by other punctuation, so the `teh` of `teh,name@example.org` is still a word
/// of its own and both addresses of `a@example.org,b@example.org` are left out.
fn links_in(token: &str) -> Vec<(usize, usize)> {
    let t = token.trim_start_matches(OPENERS);
    let lead = token.len() - t.len();
    let lower = t.to_ascii_lowercase();
    let url = lower.starts_with("www.")
        || lower.starts_with("mailto:")
        || lower.split_once("://").is_some_and(|(scheme, rest)| {
            !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) && !rest.is_empty()
        });
    if url {
        let opener = token[..lead].chars().next_back();
        let end = lead + url_len(t, opener);
        // The rest after the closing bracket or quote and the prose punctuation that follows it.
        let rest = &token[end..];
        let next = end + rest.len() - rest.trim_start_matches(|c: char| !c.is_alphanumeric() && !OPENERS.contains(&c)).len();
        let mut out = vec![(lead, end)];
        out.extend(links_in(&token[next..]).into_iter().map(|(a, b)| (next + a, next + b)));
        return out;
    }
    // The characters an unquoted local part may hold (RFC 5322 `atext` and dots); comma, colon,
    // brackets and quotes stay outside, as prose separators.
    let local_char = |c: char| c.is_alphanumeric() || ".!#$%&'*+-/=?^_`{|}~".contains(c);
    let domain_char = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-');
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (at, _) in token.match_indices('@') {
        let before = &token[..at];
        let local = before.len() - before.trim_end_matches(local_char).len();
        let after = &token[at + 1..];
        let domain = after.len() - after.trim_start_matches(domain_char).len();
        let host = after[..domain].trim_end_matches(['.', '-']);
        let dotted = host.split_once('.').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty());
        if local == 0 || !dotted {
            continue;
        }
        let (a, b) = (at - local, at + 1 + host.len());
        // `x@a.org@b.org`: the second address starts inside the first, so the two are one span.
        match out.last_mut() {
            Some(last) if a < last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The length in bytes of the URL that starts `rest`: up to the bracket or quote that closes `opener`
/// (bracket pairs nested inside the URL, as in `(https://example.org/a_(b))`, are kept), or all of
/// `rest` when nothing opened it or nothing closes it.
fn url_len(rest: &str, opener: Option<char>) -> usize {
    let Some(open) = opener else {
        return rest.len();
    };
    let close = match open {
        '(' => ')',
        '[' => ']',
        '<' => '>',
        '\u{201C}' => '\u{201D}',
        '\u{2018}' => '\u{2019}',
        _ => open,
    };
    let mut depth = 0usize;
    for (i, c) in rest.char_indices() {
        if c == close && depth == 0 {
            return i;
        }
        if c == close {
            depth -= 1;
        } else if c == open && open != close {
            depth += 1;
        }
    }
    rest.len()
}

/// A word list with frequency levels.
pub struct Dictionary {
    word_count: usize,
    /// One lowercase key shared with the suggestion buckets.
    by_lower: HashMap<Arc<str>, WordForms>,
    by_len: Vec<SuggestionBucket>,
}

struct WordForm {
    /// `None` reuses the lowercase key as the literal spelling.
    literal: Option<Box<str>>,
    rank: u8,
}

impl WordForm {
    fn spelling<'a>(&'a self, lower: &'a str) -> &'a str {
        self.literal.as_deref().unwrap_or(lower)
    }
}

struct WordForms {
    /// Most keys have one spelling. Allocate the variant list only when needed.
    first: WordForm,
    additional: Vec<WordForm>,
}

impl WordForms {
    fn iter(&self) -> impl Iterator<Item = &WordForm> {
        std::iter::once(&self.first).chain(&self.additional)
    }
}

#[derive(Default)]
struct SuggestionBucket {
    words: Vec<(Arc<str>, u8)>,
    /// All words here have the same character count. Decode only the lengths requested by a
    /// suggestion, into one allocation for the whole bucket.
    chars: OnceLock<Vec<char>>,
}

/// A misspelled word in a string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Misspelling {
    /// Byte range in the checked text.
    pub start: usize,
    pub end: usize,
    pub word: String,
}

impl Dictionary {
    /// The bundled German dictionary (decoded independently on first use).
    pub fn german() -> &'static Dictionary {
        static D: OnceLock<Dictionary> = OnceLock::new();
        D.get_or_init(|| {
            let mut s = String::new();
            let _ = flate2::read::GzDecoder::new(&include_bytes!("../../../assets/dict/de_DE-morphy-1.2.4.txt.gz")[..]).read_to_string(&mut s);
            Dictionary::from_ranked_literals(&s)
        })
    }

    /// German's `priority<TAB>surface form` format keeps literal `#` and whitespace in forms.
    fn from_ranked_literals(list: &str) -> Dictionary {
        Self::from_ranked_words(list.lines().filter_map(|line| {
            let (priority, word) = line.split_once('\t')?;
            let level = match priority {
                "10" => 10,
                "50" => 50,
                _ => return None,
            };
            Some((word, level))
        }))
    }

    /// The bundled English dictionary (decoded once).
    pub fn english() -> &'static Dictionary {
        static D: OnceLock<Dictionary> = OnceLock::new();
        D.get_or_init(|| {
            let mut s = String::new();
            let _ = flate2::read::GzDecoder::new(WORDS_GZ).read_to_string(&mut s);
            Dictionary::from_list(&s)
        })
    }

    /// Builds a dictionary from one word per line; `#NN` lines set the level of the words after.
    pub fn from_list(list: &str) -> Dictionary {
        let mut level = 50u8;
        Self::from_ranked_words(list.lines().filter_map(|line| {
            let w = line.trim();
            if let Some(l) = w.strip_prefix('#') {
                level = l.parse().unwrap_or(level);
                return None;
            }
            Some((w, level))
        }))
    }

    fn from_ranked_words<'a>(words: impl Iterator<Item = (&'a str, u8)>) -> Dictionary {
        let mut word_count = 0;
        let mut by_lower = HashMap::<Arc<str>, WordForms>::new();
        for (word, rank) in words {
            if word.is_empty() {
                continue;
            }
            let word = normalize(word);
            let lower = lower_nfc(&word);
            let literal = (word != lower).then(|| Box::from(&*word));
            let form = WordForm { literal, rank };
            match by_lower.entry(Arc::from(&*lower)) {
                Entry::Vacant(entry) => {
                    entry.insert(WordForms { first: form, additional: Vec::new() });
                }
                Entry::Occupied(mut entry) => {
                    let forms = entry.get_mut();
                    if forms.iter().any(|listed| listed.literal == form.literal) {
                        continue;
                    }
                    forms.additional.push(form);
                }
            }
            word_count += 1;
        }
        let mut by_len = Vec::<SuggestionBucket>::new();
        for (lower, forms) in &by_lower {
            let len = lower.chars().count();
            if by_len.len() <= len {
                by_len.resize_with(len + 1, SuggestionBucket::default);
            }
            let rank = forms.iter().map(|form| form.rank).min().unwrap_or(forms.first.rank);
            by_len[len].words.push((Arc::clone(lower), rank));
        }
        Dictionary { word_count, by_lower, by_len }
    }

    pub fn len(&self) -> usize {
        self.word_count
    }

    pub fn is_empty(&self) -> bool {
        self.word_count == 0
    }

    /// Whether `word` is spelled correctly (also accepting `user` words, compared without case).
    pub fn check(&self, word: &str, user: &HashSet<String>) -> bool {
        self.check_indexed(word, &user_index(user))
    }

    /// [`check`](Self::check) with `user` from [`user_index`], made once for all the words of a text.
    fn check_indexed(&self, word: &str, user: &HashSet<String>) -> bool {
        let w = normalize(word);
        let w = stem(&w);
        if is_exempt(w) {
            return true;
        }
        let lower = lower_nfc(w);
        if user.contains(&*lower) {
            return true;
        }
        let Some(forms) = self.by_lower.get(&*lower) else {
            return false;
        };
        if forms.iter().any(|form| form.spelling(&lower) == &*w) {
            return true;
        }
        let all_caps = w.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase);
        let first_cap = w.chars().next().is_some_and(char::is_uppercase) && w.chars().skip(1).all(|c| !c.is_uppercase());
        forms.iter().map(|form| form.spelling(&lower)).any(|f| {
            let f_lower = f.chars().all(|c| !c.is_uppercase());
            // "the" → "The"/"THE"; "Paris" → "PARIS"; "NASA" stays as listed (exact match above).
            all_caps || (f_lower && first_cap) || (first_cap && capitalize(f) == w)
        })
    }

    /// Up to `max` suggestions for a misspelled word, nearest first (then most common), with the
    /// word's case pattern and possessive ending applied.
    pub fn suggest(&self, word: &str, max: usize) -> Vec<String> {
        if max == 0 {
            return Vec::new();
        }
        let normalized = normalize(word);
        let (w, suffix) = normalized
            .strip_suffix("'s")
            .filter(|w| !w.is_empty())
            .map(|w| (w, "'s"))
            .or_else(|| normalized.strip_suffix("'S").filter(|w| !w.is_empty()).map(|w| (w, "'S")))
            .unwrap_or((&*normalized, ""));
        let lower = lower_nfc(w);
        let lc: Vec<char> = lower.chars().collect();
        let n = lc.len();
        let max_d = if n <= 4 { 1 } else { 2 };
        // Same letters in another order (transposed typing) ranks first among equal distances.
        let mut sorted = lc.clone();
        sorted.sort_unstable();
        let anagram = |c: &str| {
            let mut v: Vec<char> = c.chars().collect();
            v.sort_unstable();
            v == sorted
        };
        let mut found: Vec<(usize, bool, u8, &str)> = Vec::new();
        let mut rows = Rows::default();
        for len in n.saturating_sub(max_d)..=(n + max_d) {
            let Some(bucket) = self.by_len.get(len).filter(|bucket| !bucket.words.is_empty()) else {
                continue;
            };
            let chars = bucket.chars.get_or_init(|| {
                let mut chars = Vec::with_capacity(bucket.words.len() * len);
                chars.extend(bucket.words.iter().flat_map(|(word, _)| word.chars()));
                chars
            });
            for ((cand, rank), cc) in bucket.words.iter().zip(chars.chunks_exact(len)) {
                let cand = cand.as_ref();
                // The input's ending is restored below; do not append it to another possessive.
                if !suffix.is_empty() && cand.ends_with("'s") {
                    continue;
                }
                if let Some(d) = distance(&lc, cc, max_d, &mut rows) {
                    found.push((d, !anagram(cand), *rank, cand));
                }
            }
        }
        found.sort();
        let all_caps = w.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase) && w.chars().filter(|c| c.is_alphabetic()).count() > 1;
        let first_cap = w.chars().next().is_some_and(char::is_uppercase);
        let mut out: Vec<String> = Vec::new();
        for (_, _, _, cand) in found {
            // Common (lowercase) forms before proper nouns: "brwon" → "brown", then "Brown".
            let mut forms: Vec<&str> = self.by_lower.get(cand).into_iter().flat_map(WordForms::iter).map(|form| form.spelling(cand)).collect();
            forms.sort_by_key(|f| f.chars().any(char::is_uppercase));
            for form in forms {
                let mut s = if all_caps {
                    form.to_uppercase()
                } else if first_cap {
                    capitalize(form)
                } else {
                    form.to_owned()
                };
                s.push_str(suffix);
                if !out.contains(&s) && s.as_str() != &*normalized {
                    out.push(s);
                }
            }
            if out.len() >= max {
                break;
            }
        }
        out.truncate(max);
        out
    }

    /// Misspelled words of `text` in order.
    pub fn misspellings(&self, text: &str, user: &HashSet<String>) -> Vec<Misspelling> {
        let user = user_index(user);
        words(text)
            .into_iter()
            .filter(|(a, b)| !self.check_indexed(&text[*a..*b], &user))
            .map(|(a, b)| Misspelling { start: a, end: b, word: text[a..b].to_string() })
            .collect()
    }
}

/// Typographic apostrophes → `'`, and decomposed accents composed (NFC), so `cafe\u{301}`
/// looks up the same entry as `café` instead of missing it (or matching the unaccented word).
/// ASCII is already NFC with straight apostrophes, so it borrows without allocating. The
/// apostrophe variants are starters, not combining marks, so folding them before NFC
/// cannot change composition.
fn normalize(w: &str) -> Cow<'_, str> {
    if w.is_ascii() {
        return Cow::Borrowed(w);
    }
    Cow::Owned(w.chars().map(|c| if matches!(c, '\u{2019}' | '\u{2018}' | '\u{02BC}') { '\'' } else { c }).nfc().collect())
}

/// Lowercase key form: lowercase first, then NFC. Lowercasing can itself produce a
/// composable sequence (`Ϊ\u{301}` → `ϊ\u{301}` → `ΐ`; `İ` → `i\u{307}`), so composing
/// only before lowercasing leaves dictionary keys and lookups in different forms.
/// ASCII already-lowercase borrows; `str::to_lowercase` keeps final-sigma handling.
fn lower_nfc(w: &str) -> Cow<'_, str> {
    if w.is_ascii() {
        if w.bytes().any(|b| b.is_ascii_uppercase()) { Cow::Owned(w.to_ascii_lowercase()) } else { Cow::Borrowed(w) }
    } else {
        Cow::Owned(w.to_lowercase().nfc().collect())
    }
}

/// `user` with its words also in the form a check looks up ([`lower_nfc`]). User words arrive
/// lowercased but in whatever normalisation form they were typed or pasted in: composed,
/// decomposed, or mixed. A set of ASCII words has nothing to add and is borrowed as it is (a
/// word equivalent to an ASCII one, e.g. with U+212A KELVIN SIGN for `k`, is not ASCII).
fn user_index(user: &HashSet<String>) -> Cow<'_, HashSet<String>> {
    if user.iter().all(|u| u.is_ascii()) {
        return Cow::Borrowed(user);
    }
    let composed = user.iter().filter(|u| !u.is_ascii()).map(|u| lower_nfc(u).into_owned());
    Cow::Owned(user.iter().cloned().chain(composed).collect())
}

/// `w` (already normalized) without a possessive ending and outer apostrophes: the form a check looks up.
fn stem(w: &str) -> &str {
    let w = w.strip_suffix("'s").or_else(|| w.strip_suffix("'S")).filter(|b| !b.is_empty()).unwrap_or(w);
    w.trim_matches('\'')
}

/// Whether a check accepts the stem `w` whatever the dictionary: empty, with digits or with no letters.
fn is_exempt(w: &str) -> bool {
    w.is_empty() || w.chars().any(|c| c.is_numeric()) || !w.chars().any(char::is_alphabetic)
}

fn capitalize(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Byte ranges of the words in `text`: letters/digits with inner apostrophes (hyphens split)
/// and the combining marks drawn on them, so a decomposed accent stays inside its word.
pub fn words(text: &str) -> Vec<(usize, usize)> {
    let is_apos = |c: char| matches!(c, '\'' | '\u{2019}' | '\u{2018}' | '\u{02BC}');
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (i, &(b, c)) in chars.iter().enumerate() {
        let inner_apos = is_apos(c) && start.is_some() && chars.get(i + 1).is_some_and(|(_, n)| n.is_alphabetic());
        // A mark belongs to the letter before it; one with no letter before it starts no word.
        let mark = unicode_normalization::char::is_combining_mark(c)
            && start.is_some()
            && i > 0
            && (chars[i - 1].1.is_alphanumeric() || unicode_normalization::char::is_combining_mark(chars[i - 1].1));
        if c.is_alphanumeric() || inner_apos || mark {
            start.get_or_insert(b);
        } else if let Some(s) = start.take() {
            out.push((s, b));
        }
    }
    if let Some(s) = start {
        out.push((s, text.len()));
    }
    out
}

/// Scratch rows for [`distance`].
#[derive(Default)]
struct Rows {
    prev2: Vec<usize>,
    prev: Vec<usize>,
    cur: Vec<usize>,
}

/// Damerau–Levenshtein (optimal string alignment) distance between `a` and `b` in chars, or None
/// when above `max`. Exposed for "did you mean" hints elsewhere (engine command ids, #3674).
pub fn edit_distance(a: &str, b: &str, max: usize) -> Option<usize> {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    distance(&a, &b, max, &mut Rows::default())
}

/// Damerau–Levenshtein (optimal string alignment) distance, or None when above `max`.
fn distance(a: &[char], b: &[char], max: usize, rows: &mut Rows) -> Option<usize> {
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > max {
        return None;
    }
    let Rows { prev2, prev, cur } = rows;
    prev2.clear();
    prev2.resize(m + 1, 0);
    prev.clear();
    prev.extend(0..=m);
    cur.clear();
    cur.resize(m + 1, 0);
    for i in 1..=n {
        cur[0] = i;
        let mut row_min = cur[0];
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(prev2[j - 2] + 1);
            }
            cur[j] = v;
            row_min = row_min.min(v);
        }
        if row_min > max {
            return None;
        }
        std::mem::swap(prev2, prev);
        std::mem::swap(prev, cur);
    }
    (prev[m] <= max).then_some(prev[m])
}

#[cfg(test)]
#[path = "spell_language_tests.rs"]
mod language_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> HashSet<String> {
        HashSet::new()
    }

    #[test]
    fn all_caps_possessive_is_accepted() {
        let d = Dictionary::english();
        for w in ["MOTHER'S", "MONDAY'S", "Mother's", "mother's", "MOTHER’S"] {
            assert!(d.check(w, &none()), "{w}");
        }
        assert!(!d.check("MOTHER'SX", &none()));
    }

    #[test]
    fn bundled_dictionary_loads() {
        let d = Dictionary::english();
        assert!(d.len() > 70_000, "{}", d.len());
        for w in ["the", "The", "THE", "color", "colors", "running", "don't", "don’t", "Paris", "PARIS", "photographer's", "NASA"] {
            assert!(d.check(w, &none()), "{w}");
        }
        for w in ["teh", "recieve", "paris", "Photograpy", "zxqv"] {
            assert!(!d.check(w, &none()), "{w}");
        }
        // Numbers and symbols are never flagged.
        assert!(d.check("2026", &none()) && d.check("B2B", &none()));
    }

    #[test]
    fn suggestions_rank_by_distance_then_frequency() {
        let d = Dictionary::english();
        assert_eq!(d.suggest("teh", 3)[0], "the");
        assert!(d.suggest("recieve", 5).contains(&"receive".to_string()));
        assert_eq!(d.suggest("Wrold", 1), vec!["World".to_string()]);
        assert_eq!(d.suggest("brwon", 1), vec!["brown".to_string()]);
        assert_eq!(d.suggest("HELO", 5).first().map(|s| s.chars().all(|c| c.is_uppercase())), Some(true));
    }

    #[test]
    fn possessive_suggestions_keep_the_ending_and_case() {
        let d = Dictionary::from_list("#10\nworld\nworlds\nMonday\n");
        for (word, want) in [("wrold's", "world's"), ("Wrold's", "World's"), ("WROLD'S", "WORLD'S"), ("WROLD's", "WORLD's"), ("Mnday's", "Monday's")] {
            assert_eq!(d.suggest(word, 1), vec![want.to_string()], "{word}");
        }
        assert!(d.suggest("wrold's", 0).is_empty());
        assert_eq!(d.suggest("wrold", 1), vec!["world".to_string()]);
    }

    #[test]
    fn possessive_suggestions_normalize_apostrophes_without_doubling_the_ending() {
        let d = Dictionary::from_list("world\nworld's\n");
        for apostrophe in ['\'', '\u{2019}', '\u{2018}', '\u{02BC}'] {
            assert_eq!(d.suggest(&format!("wrold{apostrophe}s"), 1), vec!["world's".to_string()]);
        }
        assert!(d.suggest("world's", 8).is_empty(), "a listed possessive must not gain a second ending");
    }

    #[test]
    fn bundled_dictionary_suggests_a_correction_for_a_misspelled_possessive() {
        let d = Dictionary::english();
        let text = "The wrold's best photo.";
        let found = d.misspellings(text, &none());
        assert_eq!(found, vec![Misspelling { start: 4, end: 11, word: "wrold's".into() }]);
        assert_eq!(d.suggest(&found[0].word, 1), vec!["world's".to_string()]);
        assert!(d.check("world's", &none()));
    }

    #[test]
    fn misspellings_and_user_words() {
        let d = Dictionary::from_list("#10\nhello\nworld\nParis\n");
        let text = "Hello wrld, Paris paris photocraft 42x";
        let m: Vec<String> = d.misspellings(text, &none()).into_iter().map(|m| m.word).collect();
        assert_eq!(m, vec!["wrld", "paris", "photocraft"]);
        let user: HashSet<String> = ["photocraft".to_string()].into();
        assert_eq!(d.misspellings(text, &user).len(), 2);
        let mm = &d.misspellings(text, &none())[0];
        assert_eq!(&text[mm.start..mm.end], "wrld");
    }

    #[test]
    fn normalized_apostrophes_stay_inside_words() {
        let d = Dictionary::english();
        for word in ["doesn't", "doesn\u{2019}t", "doesn\u{2018}t", "doesn\u{02BC}t"] {
            let text = format!("({word})");
            assert!(d.check(word, &none()), "{word}");
            assert_eq!(words(&text), vec![(1, 1 + word.len())], "{word}");
        }
    }

    #[test]
    fn normalized_contractions_are_not_reported_as_misspellings() {
        let d = Dictionary::english();
        for word in ["doesn't", "doesn\u{2019}t", "doesn\u{2018}t", "doesn\u{02BC}t"] {
            let text = format!("({word})");
            let found = d.misspellings(&text, &none());
            assert!(found.is_empty(), "{word}: {found:?}");
        }
        let typo = "doesn\u{2018}tt";
        let found = d.misspellings(typo, &none());
        assert_eq!(found, vec![Misspelling { start: 0, end: typo.len(), word: typo.into() }]);
    }

    /// `cargo test --release -p photocraft-text -- --ignored --nocapture spell_timing`
    #[test]
    #[ignore]
    fn spell_timing() {
        let t = std::time::Instant::now();
        let d = Dictionary::english();
        let load = t.elapsed();
        let t = std::time::Instant::now();
        for w in ["recieve", "teh", "photograpy", "definately", "seperate", "wierd", "acommodate", "begining", "occurence", "untill"] {
            let _ = d.suggest(w, 8);
        }
        eprintln!("load {load:?}, suggest {:?}/word", t.elapsed() / 10);
    }

    #[test]
    fn decomposed_accents_check_like_precomposed() {
        // `café` is listed, `cafe` is not: decomposed text (as macOS often supplies) must not
        // be flagged, and its token must include the combining mark.
        let d = Dictionary::english();
        let decomposed = "cafe\u{301}";
        assert!(d.check("café", &none()) && !d.check("cafe", &none()));
        assert!(d.check(decomposed, &none()), "{decomposed:?}");
        assert!(d.check("CAFE\u{301}", &none()));
        assert!(d.misspellings(&format!("The {decomposed} is open."), &none()).is_empty());
        assert_eq!(words(decomposed), vec![(0, decomposed.len())]);
        // A misspelling keeps its mark inside the reported range, and suggestions are
        // computed from the composed form.
        let typo = "cafe\u{301}z";
        assert_eq!(d.misspellings(typo, &none()), vec![Misspelling { start: 0, end: typo.len(), word: typo.into() }]);
        assert!(d.suggest(typo, 5).contains(&"café".to_string()), "{:?}", d.suggest(typo, 5));
        // German umlauts, capitalised, against a dictionary built from decomposed entries.
        let g = Dictionary::from_list("Ma\u{308}dchen\nscho\u{308}n\n");
        assert!(g.check("Mädchen", &none()) && g.check("Ma\u{308}dchen", &none()));
        assert!(g.check("schön", &none()) && g.check("scho\u{308}n", &none()));
        assert!(!g.check("Madchen", &none()) && !g.check("schon", &none()));
        // A user word matches in either form; a stray mark starts no word.
        let user: HashSet<String> = ["cafe\u{301}".to_string(), "re\u{301}sume\u{301}".to_string()].into();
        assert!(Dictionary::from_list("").check("café", &user));
        assert!(Dictionary::from_list("").check("résumé", &user));
        // A user word stored with mixed composed/decomposed accents still matches either
        // spelling of the checked word (and vice versa).
        for stored in ["re\u{301}sumé", "résume\u{301}"] {
            let user: HashSet<String> = [stored.to_string()].into();
            assert!(Dictionary::from_list("").check("résumé", &user), "{stored:?}");
            assert!(Dictionary::from_list("").check("re\u{301}sume\u{301}", &user), "{stored:?}");
            assert!(Dictionary::from_list("").misspellings("résumé RE\u{301}SUMÉ", &user).is_empty(), "{stored:?}");
        }
        // Words that are all ASCII need no second form: the set is used as it is.
        let ascii: HashSet<String> = ["photocraft".to_string()].into();
        assert!(matches!(user_index(&ascii), Cow::Borrowed(_)));
        // Multi-stage composition: Vietnamese ế is e + circumflex + acute.
        let v = Dictionary::from_list("tiếng\n");
        assert!(v.check("tie\u{302}\u{301}ng", &none()));
        assert_eq!(words("tie\u{302}\u{301}ng"), vec![(0, "tie\u{302}\u{301}ng".len())]);
        assert_eq!(words("\u{301}cafe"), vec![(2, 6)]);
    }

    #[test]
    fn lowercase_then_nfc_keys_match_lookups() {
        // Lowercasing Ϊ+acute yields ϊ+acute, which only NFC after lowercasing composes
        // to ΐ. Dictionary construction, check and suggest must all use that order.
        assert_eq!(lower_nfc("Ϊ\u{301}"), "ΐ");
        assert_eq!(lower_nfc("İ"), "i\u{307}");
        assert_eq!(lower_nfc("ΟΣ"), "ος"); // final sigma preserved
        let d = Dictionary::from_list("Ϊ\u{301}\nİstanbul\n");
        assert!(d.check("Ϊ\u{301}", &none()));
        assert!(d.check("İstanbul", &none()) && d.check("İSTANBUL", &none()));
        assert!(!d.check("istanbul", &none())); // proper noun, and İ is not plain i
        // ASCII needs no normalisation or lowercasing allocation.
        let ascii = "cafe";
        assert!(matches!(normalize(ascii), Cow::Borrowed(p) if std::ptr::eq(p, ascii)));
        assert!(matches!(lower_nfc(ascii), Cow::Borrowed(p) if std::ptr::eq(p, ascii)));
        assert_eq!(lower_nfc("Cafe"), "cafe");
        // A user word in a canonically equivalent non-ASCII form still matches an
        // ASCII checked word: U+212A KELVIN SIGN lowercases/NFCs to plain `k`, so
        // the user-dictionary scan must not be skipped just because `lower` is ASCII.
        let user: HashSet<String> = ["\u{212A}elvin".to_string()].into();
        assert!(Dictionary::from_list("").check("kelvin", &user));
        assert!(Dictionary::from_list("").check("Kelvin", &user));
        // Byte ranges still span the original decomposed token.
        let text = "a cafe\u{301}z b";
        assert_eq!(words(text), vec![(0, 1), (2, 9), (10, 11)]);
    }

    #[test]
    fn tokenizer_and_distance() {
        let t = "it's well-known 'quoted' café";
        let w: Vec<&str> = words(t).into_iter().map(|(a, b)| &t[a..b]).collect();
        assert_eq!(w, vec!["it's", "well", "known", "quoted", "café"]);
        let c = |s: &str| s.chars().collect::<Vec<char>>();
        let mut r = Rows::default();
        assert_eq!(distance(&c("teh"), &c("the"), 2, &mut r), Some(1));
        assert_eq!(distance(&c("teh"), &c("toe"), 2, &mut r), Some(2));
        assert_eq!(distance(&c("teh"), &c("banana"), 2, &mut r), None);
        assert_eq!(edit_distance("edit.undoo", "edit.undo", 2), Some(1));
        assert_eq!(edit_distance("teh", "banana", 2), None);
    }
}
