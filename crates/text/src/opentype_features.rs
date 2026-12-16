//! Which OpenType features a face offers to a run of text (#18314).
//!
//! A shaper applies a face's features through the language system of the text's script and language: the script
//! the run's characters are written in picks a script table of the face's `GSUB` and `GPOS` (else `DFLT`, `dflt` or
//! `latn`, as a shaper falls back), and the run's language picks one of that script's language systems. A language
//! the face has no entry for uses the script's default language system. So the same face can offer a different set
//! of features for each language. A run with no language set gets every feature the face lists (the font-only
//! result).

use skrifa::FontRef;
use skrifa::raw::tables::layout::{FeatureList, ScriptList, ScriptTags};
use skrifa::raw::types::Tag;
use skrifa::raw::{ReadError, TableProvider};

/// The feature tags a face offers to one run, from [`crate::FontDb::opentype_features_at`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AvailableFeatures {
    /// Sorted, without repeats.
    tags: Vec<Tag>,
    /// The run has a language, so `tags` come from one language system rather than the whole face.
    by_language: bool,
}

impl AvailableFeatures {
    /// Whether the face offers the feature `tag` (`"liga"`, `"ss01"`, ...) to the run. A tag that is not four
    /// bytes is never offered.
    pub fn contains(&self, tag: &str) -> bool {
        <[u8; 4]>::try_from(tag.as_bytes()).is_ok_and(|bytes| self.tags.binary_search(&Tag::new(&bytes)).is_ok())
    }

    /// Whether the run has a language: the tags are that language's (or the script's default language system),
    /// not every feature of the face.
    pub fn by_language(&self) -> bool {
        self.by_language
    }

    /// The feature tags, sorted, as strings (`"frac"`).
    pub fn tags(&self) -> Vec<String> {
        self.tags.iter().map(Tag::to_string).collect()
    }
}

/// The features `font` offers to text written in `text` with the BCP-47 `language` (`None`: no language set).
pub(crate) fn features_for(font: &FontRef<'_>, text: &str, language: Option<&str>) -> AvailableFeatures {
    let language = language.map(str::trim).filter(|l| !l.is_empty());
    let script = text.chars().find_map(unicode_script).map(ScriptTags::from_unicode);
    let scripts: &[Tag] = script.as_deref().unwrap_or(&[]);
    let lookup = language.map(language_system_tag);
    let mut tags = Vec::new();
    if let Ok(gsub) = font.gsub() {
        collect(gsub.script_list(), gsub.feature_list(), scripts, lookup, &mut tags);
    }
    if let Ok(gpos) = font.gpos() {
        collect(gpos.script_list(), gpos.feature_list(), scripts, lookup, &mut tags);
    }
    tags.sort_unstable();
    tags.dedup();
    AvailableFeatures { tags, by_language: language.is_some() }
}

/// Adds the feature tags of one layout table to `out`. `language`: `None` for a run with no language (every
/// feature the table lists), `Some(None)` for a language with no OpenType tag (the script's default language
/// system), else the language system's tag.
fn collect(
    scripts: Result<ScriptList<'_>, ReadError>,
    features: Result<FeatureList<'_>, ReadError>,
    wanted: &[Tag],
    language: Option<Option<Tag>>,
    out: &mut Vec<Tag>,
) {
    let Ok(features) = features else { return };
    let records = features.feature_records();
    let Some(language) = language else {
        out.extend(records.iter().map(|record| record.feature_tag()));
        return;
    };
    let Ok(scripts) = scripts else { return };
    // The run's script, else DFLT, dflt or latn, as a shaper picks it.
    let Some(selected) = scripts.select(wanted) else { return };
    let Ok(script) = scripts.get(selected.index) else { return };
    let own = language.and_then(|tag| script.lang_sys_index_for_tag(tag)).and_then(|index| script.lang_sys(index).ok()).map(|found| found.element);
    let Some(system) = own.or_else(|| script.default_lang_sys().and_then(Result::ok)) else { return };
    let required = system.required_feature_index();
    let indices = system.feature_indices().iter().map(|index| index.get()).chain((required != 0xFFFF).then_some(required));
    out.extend(indices.filter_map(|index| records.get(usize::from(index)).map(|record| record.feature_tag())));
}

/// The ISO 15924 code of the script `c` is written in, for the scripts whose fonts carry language systems; `None`
/// for digits, punctuation, spaces and symbols, which take the script of the text around them.
fn unicode_script(c: char) -> Option<Tag> {
    let code: &[u8; 4] = match c as u32 {
        0x41..=0x5A | 0x61..=0x7A | 0xAA | 0xBA | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x24F | 0x1E00..=0x1EFF | 0xFF21..=0xFF3A | 0xFF41..=0xFF5A => b"Latn",
        0x370..=0x3FF | 0x1F00..=0x1FFF => b"Grek",
        0x400..=0x52F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => b"Cyrl",
        0x531..=0x58F => b"Armn",
        0x591..=0x5FF | 0xFB1D..=0xFB4F => b"Hebr",
        0x600..=0x6FF | 0x750..=0x77F | 0x870..=0x8FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => b"Arab",
        0x700..=0x74F => b"Syrc",
        0x780..=0x7BF => b"Thaa",
        0x900..=0x97F | 0xA8E0..=0xA8FF => b"Deva",
        0x980..=0x9FF => b"Beng",
        0xA00..=0xA7F => b"Guru",
        0xA80..=0xAFF => b"Gujr",
        0xB00..=0xB7F => b"Orya",
        0xB80..=0xBFF => b"Taml",
        0xC00..=0xC7F => b"Telu",
        0xC80..=0xCFF => b"Knda",
        0xD00..=0xD7F => b"Mlym",
        0xD80..=0xDFF => b"Sinh",
        0xE00..=0xE7F => b"Thai",
        0xE80..=0xEFF => b"Laoo",
        0xF00..=0xFFF => b"Tibt",
        0x1000..=0x109F => b"Mymr",
        0x10A0..=0x10FF | 0x2D00..=0x2D2F => b"Geor",
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF | 0xFFA0..=0xFFDC => b"Hang",
        0x1200..=0x139F => b"Ethi",
        0x1780..=0x17FF | 0x19E0..=0x19FF => b"Khmr",
        0x1800..=0x18AF => b"Mong",
        0x3041..=0x309F => b"Hira",
        0x30A1..=0x30FA | 0x30FD..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF6F | 0xFF71..=0xFF9D => b"Kana",
        0x2E80..=0x2FDF | 0x3005 | 0x3007 | 0x3021..=0x3029 | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF => b"Hani",
        _ => return None,
    };
    Some(Tag::new(code))
}

/// The OpenType language system tag of a BCP-47 language (`en-US`, `ja`, `zh-Hant-TW`), from the OpenType
/// language system tag registry; `None` for a language without one here (the script's default language system
/// applies).
pub(crate) fn language_system_tag(bcp47: &str) -> Option<Tag> {
    let lower = bcp47.trim().to_ascii_lowercase().replace('_', "-");
    let mut parts = lower.split('-');
    let primary = parts.next()?;
    // RFC 5646: a singleton starts extensions or private use; their values do not choose the language.
    let rest: Vec<&str> = parts.take_while(|part| part.len() != 1).collect();
    let tag: &[u8; 4] = match primary {
        "zh" if rest.contains(&"hk") => b"ZHH ",
        "zh" if rest.iter().any(|part| matches!(*part, "hant" | "tw" | "mo")) => b"ZHT ",
        "zh" => b"ZHS ",
        "af" => b"AFK ",
        "am" => b"AMH ",
        "ar" => b"ARA ",
        "az" => b"AZE ",
        "be" => b"BEL ",
        "bg" => b"BGR ",
        "bn" => b"BEN ",
        "bo" => b"TIB ",
        "bs" => b"BOS ",
        "ca" => b"CAT ",
        "cs" => b"CSY ",
        "cv" => b"CHU ",
        "cy" => b"WEL ",
        "da" => b"DAN ",
        "de" => b"DEU ",
        "dz" => b"DZN ",
        "el" => b"ELL ",
        "en" => b"ENG ",
        "es" => b"ESP ",
        "et" => b"ETI ",
        "eu" => b"EUQ ",
        "fa" => b"FAR ",
        "fi" => b"FIN ",
        "fil" | "tl" => b"PIL ",
        "fr" => b"FRA ",
        "ga" => b"IRI ",
        "gl" => b"GAL ",
        "gu" => b"GUJ ",
        "he" | "iw" => b"IWR ",
        "hi" => b"HIN ",
        "hr" => b"HRV ",
        "hu" => b"HUN ",
        "hy" => b"HYE ",
        "id" | "in" => b"IND ",
        "is" => b"ISL ",
        "it" => b"ITA ",
        "ja" => b"JAN ",
        "ka" => b"KAT ",
        "kk" => b"KAZ ",
        "km" => b"KHM ",
        "kn" => b"KAN ",
        "ko" => b"KOR ",
        "ku" | "ckb" => b"KUR ",
        "ky" => b"KIR ",
        "la" => b"LAT ",
        "lo" => b"LAO ",
        "lt" => b"LTH ",
        "lv" => b"LVI ",
        "mk" => b"MKD ",
        "ml" => b"MAL ",
        "mn" => b"MNG ",
        "mo" => b"MOL ",
        "mr" => b"MAR ",
        "ms" => b"MLY ",
        "mt" => b"MTS ",
        "my" => b"BRM ",
        "nb" | "no" => b"NOR ",
        "ne" => b"NEP ",
        "nl" => b"NLD ",
        "nn" => b"NYN ",
        "or" => b"ORI ",
        "pa" => b"PAN ",
        "pl" => b"PLK ",
        "ps" => b"PAS ",
        "pt" => b"PTG ",
        "ro" => b"ROM ",
        "ru" => b"RUS ",
        "sa" => b"SAN ",
        "sd" => b"SND ",
        "si" => b"SNH ",
        "sk" => b"SKY ",
        "sl" => b"SLV ",
        "sq" => b"SQI ",
        "sr" => b"SRB ",
        "sv" => b"SVE ",
        "sw" => b"SWK ",
        "ta" => b"TAM ",
        "te" => b"TEL ",
        "th" => b"THA ",
        "tr" => b"TRK ",
        "tt" => b"TAT ",
        "ug" => b"UYG ",
        "uk" => b"UKR ",
        "ur" => b"URD ",
        "uz" => b"UZB ",
        "vi" => b"VIT ",
        "yi" => b"JII ",
        _ => return None,
    };
    Some(Tag::new(tag))
}
