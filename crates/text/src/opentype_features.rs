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

/// The features `font` offers to the character at byte `at` of `text`, set in the BCP-47 `language` (`None`: no
/// language set). The script of that character picks the script table ([`script_at`]).
pub(crate) fn features_for(font: &FontRef<'_>, text: &str, at: usize, language: Option<&str>) -> AvailableFeatures {
    let language = language.map(str::trim).filter(|l| !l.is_empty());
    // A run with no language gets every feature the face lists, whatever the script: the text is not scanned.
    let script = language.and_then(|_| script_at(text, at)).map(ScriptTags::from_unicode);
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

/// The script of the character at byte `at` of `text` (floored to a character boundary; past the end, the end), as
/// a shaper splits text into script runs: a character with no script of its own takes the script of the text before
/// it, else of the text after it. So other text of the same style run never decides it (#18314).
fn script_at(text: &str, at: usize) -> Option<Tag> {
    let (before, after) = text.split_at_checked(text.floor_char_boundary(at)).unwrap_or((text, ""));
    let mut after = after.chars();
    after.next().and_then(unicode_script).or_else(|| before.chars().rev().find_map(unicode_script)).or_else(|| after.find_map(unicode_script))
}

/// The ISO 15924 code of the script `c` is written in, for the scripts whose fonts carry language systems; `Zzzz`
/// (the unknown script) for a letter of any other script (N'Ko, Cherokee, Javanese, ...) and for code points no
/// script claims; `None` for the characters of the Unicode Common and Inherited scripts (digits, punctuation, spaces,
/// symbols, combining marks), which take the script of the text around them ([`is_common_or_inherited`]).
///
/// The ranges are those of the Unicode Script property (Unicode 18.0 `Scripts.txt`) for each script listed, so a
/// letter outside its script's main block (a Greek or Cyrillic phonetic letter, Coptic, the Armenian ligatures,
/// Georgian Mtavruli) reads its own script, and the Common and Inherited characters inside the blocks (the Arabic
/// comma and tatweel, the Devanagari dandas, the Thai currency sign) read none. A letter of a script not listed has a
/// script of its own too: it never borrows the script of the text around it (#18314).
fn unicode_script(c: char) -> Option<Tag> {
    let code: &[u8; 4] = match c as u32 {
        0x41..=0x5A
        | 0x61..=0x7A
        | 0xAA
        | 0xBA
        | 0xC0..=0xD6
        | 0xD8..=0xF6
        | 0xF8..=0x2B8
        | 0x2E0..=0x2E4
        | 0x1D00..=0x1D25
        | 0x1D2C..=0x1D5C
        | 0x1D62..=0x1D65
        | 0x1D6B..=0x1D77
        | 0x1D79..=0x1DBE
        | 0x1E00..=0x1EFF
        | 0x2071
        | 0x207F
        | 0x2090..=0x209F
        | 0x212A..=0x212B
        | 0x2132
        | 0x214E
        | 0x2160..=0x2188
        | 0x2C60..=0x2C7F
        | 0xA722..=0xA787
        | 0xA78B..=0xA7DD
        | 0xA7E2
        | 0xA7F1..=0xA7FF
        | 0xAB30..=0xAB5A
        | 0xAB5C..=0xAB64
        | 0xAB66..=0xAB69
        | 0xAB6C..=0xAB6D
        | 0xFB00..=0xFB06
        | 0xFF21..=0xFF3A
        | 0xFF41..=0xFF5A
        | 0x10780..=0x10785
        | 0x10787..=0x107B0
        | 0x107B2..=0x107BF
        | 0x1DF00..=0x1DF81
        | 0x1DF90..=0x1DF96
        | 0x1DFCD..=0x1DFF2
        | 0x1DFF5..=0x1DFFF => b"Latn",
        0x370..=0x373
        | 0x375..=0x377
        | 0x37A..=0x37D
        | 0x37F
        | 0x384
        | 0x386
        | 0x388..=0x38A
        | 0x38C
        | 0x38E..=0x3A1
        | 0x3A3..=0x3E1
        | 0x3F0..=0x3FF
        | 0x1D26..=0x1D2A
        | 0x1D5D..=0x1D61
        | 0x1D66..=0x1D6A
        | 0x1DBF
        | 0x1F00..=0x1F15
        | 0x1F18..=0x1F1D
        | 0x1F20..=0x1F45
        | 0x1F48..=0x1F4D
        | 0x1F50..=0x1F57
        | 0x1F59
        | 0x1F5B
        | 0x1F5D
        | 0x1F5F..=0x1F7D
        | 0x1F80..=0x1FB4
        | 0x1FB6..=0x1FC4
        | 0x1FC6..=0x1FD3
        | 0x1FD6..=0x1FDB
        | 0x1FDD..=0x1FEF
        | 0x1FF2..=0x1FF4
        | 0x1FF6..=0x1FFE
        | 0x2126
        | 0xAB65
        | 0x10140..=0x1018E
        | 0x101A0
        | 0x1D200..=0x1D245
        | 0x1DFF3..=0x1DFF4 => b"Grek",
        0x3E2..=0x3EF | 0x2C80..=0x2CF3 | 0x2CF9..=0x2CFF => b"Copt",
        0x400..=0x484
        | 0x487..=0x52F
        | 0x1C80..=0x1C8A
        | 0x1D2B
        | 0x1D78
        | 0x2DE0..=0x2DFF
        | 0xA640..=0xA69F
        | 0xFE2E..=0xFE2F
        | 0x1E030..=0x1E06D
        | 0x1E08F => b"Cyrl",
        0x531..=0x556 | 0x558..=0x58F | 0xFB13..=0xFB17 => b"Armn",
        0x591..=0x5C9 | 0x5D0..=0x5EA | 0x5EF..=0x5F4 | 0xFB1D..=0xFB36 | 0xFB38..=0xFB3C | 0xFB3E | 0xFB40..=0xFB41 | 0xFB43..=0xFB44 | 0xFB46..=0xFB4F => {
            b"Hebr"
        }
        0x600..=0x604
        | 0x606..=0x60B
        | 0x60D..=0x61A
        | 0x61C..=0x61E
        | 0x620..=0x63F
        | 0x641..=0x64A
        | 0x656..=0x66F
        | 0x671..=0x6DC
        | 0x6DE..=0x6FF
        | 0x750..=0x77F
        | 0x870..=0x891
        | 0x897..=0x8E1
        | 0x8E3..=0x8FF
        | 0xFB50..=0xFD3D
        | 0xFD40..=0xFDCF
        | 0xFDF0..=0xFDFF
        | 0xFE70..=0xFE74
        | 0xFE76..=0xFEFC
        | 0x10E60..=0x10E7E
        | 0x10EC2..=0x10EC7
        | 0x10EC9..=0x10EEE
        | 0x10EF0..=0x10EFF
        | 0x1EE00..=0x1EE03
        | 0x1EE05..=0x1EE1F
        | 0x1EE21..=0x1EE22
        | 0x1EE24
        | 0x1EE27
        | 0x1EE29..=0x1EE32
        | 0x1EE34..=0x1EE37
        | 0x1EE39
        | 0x1EE3B
        | 0x1EE42
        | 0x1EE47
        | 0x1EE49
        | 0x1EE4B
        | 0x1EE4D..=0x1EE4F
        | 0x1EE51..=0x1EE52
        | 0x1EE54
        | 0x1EE57
        | 0x1EE59
        | 0x1EE5B
        | 0x1EE5D
        | 0x1EE5F
        | 0x1EE61..=0x1EE62
        | 0x1EE64
        | 0x1EE67..=0x1EE6A
        | 0x1EE6C..=0x1EE72
        | 0x1EE74..=0x1EE77
        | 0x1EE79..=0x1EE7C
        | 0x1EE7E
        | 0x1EE80..=0x1EE89
        | 0x1EE8B..=0x1EE9B
        | 0x1EEA1..=0x1EEA3
        | 0x1EEA5..=0x1EEA9
        | 0x1EEAB..=0x1EEBB
        | 0x1EEF0..=0x1EEF1 => b"Arab",
        0x700..=0x70D | 0x70F..=0x74A | 0x74D..=0x74F | 0x860..=0x86A => b"Syrc",
        0x780..=0x7B1 => b"Thaa",
        0x900..=0x950 | 0x955..=0x963 | 0x966..=0x97F | 0xA8E0..=0xA8FF | 0x11B00..=0x11B0A => b"Deva",
        0x980..=0x983
        | 0x985..=0x98C
        | 0x98F..=0x990
        | 0x993..=0x9A8
        | 0x9AA..=0x9B0
        | 0x9B2
        | 0x9B6..=0x9B9
        | 0x9BC..=0x9C4
        | 0x9C7..=0x9C8
        | 0x9CB..=0x9CE
        | 0x9D7
        | 0x9DC..=0x9DD
        | 0x9DF..=0x9E3
        | 0x9E6..=0x9FE
        | 0x11DF0..=0x11DF1 => b"Beng",
        0xA01..=0xA03
        | 0xA05..=0xA0A
        | 0xA0F..=0xA10
        | 0xA13..=0xA28
        | 0xA2A..=0xA30
        | 0xA32..=0xA33
        | 0xA35..=0xA36
        | 0xA38..=0xA39
        | 0xA3C
        | 0xA3E..=0xA42
        | 0xA47..=0xA48
        | 0xA4B..=0xA4D
        | 0xA51
        | 0xA59..=0xA5C
        | 0xA5E
        | 0xA66..=0xA76 => b"Guru",
        0xA81..=0xA83
        | 0xA85..=0xA8D
        | 0xA8F..=0xA91
        | 0xA93..=0xAA8
        | 0xAAA..=0xAB0
        | 0xAB2..=0xAB3
        | 0xAB5..=0xAB9
        | 0xABC..=0xAC5
        | 0xAC7..=0xAC9
        | 0xACB..=0xACD
        | 0xAD0
        | 0xAE0..=0xAE3
        | 0xAE6..=0xAF1
        | 0xAF9..=0xAFF => b"Gujr",
        0xB01..=0xB03
        | 0xB05..=0xB0C
        | 0xB0F..=0xB10
        | 0xB13..=0xB28
        | 0xB2A..=0xB30
        | 0xB32..=0xB33
        | 0xB35..=0xB39
        | 0xB3C..=0xB44
        | 0xB47..=0xB48
        | 0xB4B..=0xB4D
        | 0xB53..=0xB57
        | 0xB5C..=0xB5D
        | 0xB5F..=0xB63
        | 0xB66..=0xB77 => b"Orya",
        0xB82..=0xB83
        | 0xB85..=0xB8A
        | 0xB8E..=0xB90
        | 0xB92..=0xB95
        | 0xB99..=0xB9A
        | 0xB9C
        | 0xB9E..=0xB9F
        | 0xBA3..=0xBA4
        | 0xBA8..=0xBAA
        | 0xBAE..=0xBB9
        | 0xBBE..=0xBC2
        | 0xBC6..=0xBC8
        | 0xBCA..=0xBCD
        | 0xBD0
        | 0xBD7
        | 0xBE6..=0xBFA
        | 0x11FC0..=0x11FF1
        | 0x11FFF => b"Taml",
        0xC00..=0xC0C
        | 0xC0E..=0xC10
        | 0xC12..=0xC28
        | 0xC2A..=0xC39
        | 0xC3C..=0xC44
        | 0xC46..=0xC48
        | 0xC4A..=0xC4D
        | 0xC55..=0xC56
        | 0xC58..=0xC5A
        | 0xC5C..=0xC5D
        | 0xC60..=0xC63
        | 0xC66..=0xC6F
        | 0xC77..=0xC7F => b"Telu",
        0xC80..=0xC8C
        | 0xC8E..=0xC90
        | 0xC92..=0xCA8
        | 0xCAA..=0xCB3
        | 0xCB5..=0xCB9
        | 0xCBC..=0xCC4
        | 0xCC6..=0xCC8
        | 0xCCA..=0xCCD
        | 0xCD5..=0xCD6
        | 0xCDC..=0xCDE
        | 0xCE0..=0xCE3
        | 0xCE6..=0xCEF
        | 0xCF1..=0xCF3 => b"Knda",
        0xD00..=0xD0C | 0xD0E..=0xD10 | 0xD12..=0xD44 | 0xD46..=0xD48 | 0xD4A..=0xD4F | 0xD54..=0xD63 | 0xD66..=0xD7F => b"Mlym",
        0xD81..=0xD83
        | 0xD85..=0xD96
        | 0xD9A..=0xDB1
        | 0xDB3..=0xDBB
        | 0xDBD
        | 0xDC0..=0xDC6
        | 0xDCA
        | 0xDCF..=0xDD4
        | 0xDD6
        | 0xDD8..=0xDDF
        | 0xDE6..=0xDEF
        | 0xDF2..=0xDF4
        | 0x111E1..=0x111F4 => b"Sinh",
        0xE01..=0xE3A | 0xE40..=0xE5B => b"Thai",
        0xE81..=0xE82
        | 0xE84
        | 0xE86..=0xE8A
        | 0xE8C..=0xEA3
        | 0xEA5
        | 0xEA7..=0xEBD
        | 0xEC0..=0xEC4
        | 0xEC6
        | 0xEC8..=0xECE
        | 0xED0..=0xED9
        | 0xEDC..=0xEDF => b"Laoo",
        0xF00..=0xF47 | 0xF49..=0xF6C | 0xF71..=0xF97 | 0xF99..=0xFBC | 0xFBE..=0xFCC | 0xFCE..=0xFD4 | 0xFD9..=0xFDA => b"Tibt",
        0x1000..=0x109F | 0xA9E0..=0xA9FE | 0xAA60..=0xAA7F | 0x116D0..=0x116E3 => b"Mymr",
        0x10A0..=0x10C5 | 0x10C7 | 0x10CD | 0x10D0..=0x10FA | 0x10FC..=0x10FF | 0x1C90..=0x1CBA | 0x1CBD..=0x1CBF | 0x2D00..=0x2D25 | 0x2D27 | 0x2D2D => {
            b"Geor"
        }
        0x1100..=0x11FF
        | 0x302E..=0x302F
        | 0x3131..=0x318E
        | 0x3200..=0x321E
        | 0x3260..=0x327E
        | 0xA960..=0xA97C
        | 0xAC00..=0xD7A3
        | 0xD7B0..=0xD7C6
        | 0xD7CB..=0xD7FB
        | 0xFFA0..=0xFFBE
        | 0xFFC2..=0xFFC7
        | 0xFFCA..=0xFFCF
        | 0xFFD2..=0xFFD7
        | 0xFFDA..=0xFFDC => b"Hang",
        0x1200..=0x1248
        | 0x124A..=0x124D
        | 0x1250..=0x1256
        | 0x1258
        | 0x125A..=0x125D
        | 0x1260..=0x1288
        | 0x128A..=0x128D
        | 0x1290..=0x12B0
        | 0x12B2..=0x12B5
        | 0x12B8..=0x12BE
        | 0x12C0
        | 0x12C2..=0x12C5
        | 0x12C8..=0x12D6
        | 0x12D8..=0x1310
        | 0x1312..=0x1315
        | 0x1318..=0x135A
        | 0x135D..=0x137C
        | 0x1380..=0x1399
        | 0x2D80..=0x2D96
        | 0x2DA0..=0x2DA6
        | 0x2DA8..=0x2DAE
        | 0x2DB0..=0x2DB6
        | 0x2DB8..=0x2DBE
        | 0x2DC0..=0x2DC6
        | 0x2DC8..=0x2DCE
        | 0x2DD0..=0x2DD6
        | 0x2DD8..=0x2DDE
        | 0xAB01..=0xAB06
        | 0xAB09..=0xAB0E
        | 0xAB11..=0xAB16
        | 0xAB20..=0xAB26
        | 0xAB28..=0xAB2E
        | 0x1E7E0..=0x1E7E6
        | 0x1E7E8..=0x1E7EB
        | 0x1E7ED..=0x1E7EE
        | 0x1E7F0..=0x1E7FE => b"Ethi",
        0x1780..=0x17DD | 0x17E0..=0x17E9 | 0x17F0..=0x17F9 | 0x19E0..=0x19FF => b"Khmr",
        0x1800..=0x1801 | 0x1804 | 0x1806..=0x1819 | 0x1820..=0x1878 | 0x1880..=0x18AA | 0x11660..=0x1166C => b"Mong",
        0x3041..=0x3096 | 0x309D..=0x309F | 0x1B001..=0x1B11F | 0x1B123 | 0x1B132 | 0x1B150..=0x1B152 | 0x1F200 => b"Hira",
        0x30A1..=0x30FA
        | 0x30FD..=0x30FF
        | 0x31F0..=0x31FF
        | 0x32D0..=0x32FE
        | 0x3300..=0x3357
        | 0xFF66..=0xFF6F
        | 0xFF71..=0xFF9D
        | 0x1AFF0..=0x1AFF3
        | 0x1AFF5..=0x1AFFB
        | 0x1AFFD..=0x1AFFE
        | 0x1B000
        | 0x1B120..=0x1B122
        | 0x1B124..=0x1B128
        | 0x1B155
        | 0x1B164..=0x1B168 => b"Kana",
        0x2E80..=0x2E99
        | 0x2E9B..=0x2EF3
        | 0x2F00..=0x2FD5
        | 0x3005
        | 0x3007
        | 0x3021..=0x3029
        | 0x3038..=0x303B
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xF900..=0xFA6D
        | 0xFA70..=0xFAD9
        | 0x16FE2..=0x16FE3
        | 0x16FF0..=0x16FF6
        | 0x20000..=0x2A6DF
        | 0x2A700..=0x2B81E
        | 0x2B820..=0x2CEAD
        | 0x2CEB0..=0x2EBE0
        | 0x2EBF0..=0x2EE5D
        | 0x2F800..=0x2FA1D
        | 0x30000..=0x3134A
        | 0x31350..=0x33479 => b"Hani",
        _ if is_common_or_inherited(c) => return None,
        _ => b"Zzzz",
    };
    Some(Tag::new(code))
}

/// Whether `c`, a character outside the scripts [`unicode_script`] lists, is of the Unicode Common or Inherited
/// script: the exact Common and Inherited intervals of Unicode 17.0 `Scripts.txt`, merged only across characters of
/// the scripts [`unicode_script`] lists (which it matches first). So a character of another script (Braille, N'Ko)
/// and an unassigned code point are never in it, and keep a script of their own.
fn is_common_or_inherited(c: char) -> bool {
    matches!(
        c as u32,
        0x0..=0x2E9
            | 0x2EC..=0x374
            | 0x37E
            | 0x385..=0x387
            | 0x485..=0x486
            | 0x605..=0x6DD
            | 0x8E2..=0x965
            | 0xE3F
            | 0xFD5..=0xFD8
            | 0x10FB
            | 0x16EB..=0x16ED
            | 0x1735..=0x1736
            | 0x1802..=0x1805
            | 0x1AB0..=0x1ADD
            | 0x1AE0..=0x1AEB
            | 0x1CD0..=0x1CFA
            | 0x1DC0..=0x1DFF
            | 0x2000..=0x2064
            | 0x2066..=0x2070
            | 0x2074..=0x208E
            | 0x20A0..=0x20C1
            | 0x20D0..=0x20F0
            | 0x2100..=0x218B
            | 0x2190..=0x2429
            | 0x2440..=0x244A
            | 0x2460..=0x27FF
            | 0x2900..=0x2B73
            | 0x2B76..=0x2BFF
            | 0x2E00..=0x2E5D
            | 0x2FF0..=0x303F
            | 0x3099..=0x30FC
            | 0x3190..=0x319F
            | 0x31C0..=0x31E5
            | 0x31EF
            | 0x3220..=0x4DFF
            | 0xA700..=0xA78A
            | 0xA830..=0xA839
            | 0xA92E
            | 0xA9CF
            | 0xAB5B..=0xAB6B
            | 0xFD3E..=0xFD3F
            | 0xFE00..=0xFE19
            | 0xFE20..=0xFE52
            | 0xFE54..=0xFE66
            | 0xFE68..=0xFE6B
            | 0xFEFF
            | 0xFF01..=0xFF9F
            | 0xFFE0..=0xFFE6
            | 0xFFE8..=0xFFEE
            | 0xFFF9..=0xFFFD
            | 0x10100..=0x10102
            | 0x10107..=0x10133
            | 0x10137..=0x1013F
            | 0x10190..=0x1019C
            | 0x101D0..=0x101FD
            | 0x102E0..=0x102FB
            | 0x1133B
            | 0x1BCA0..=0x1BCA3
            | 0x1CC00..=0x1CCFC
            | 0x1CD00..=0x1CEB3
            | 0x1CEBA..=0x1CED0
            | 0x1CEE0..=0x1CEF0
            | 0x1CF00..=0x1CF2D
            | 0x1CF30..=0x1CF46
            | 0x1CF50..=0x1CFC3
            | 0x1D000..=0x1D0F5
            | 0x1D100..=0x1D126
            | 0x1D129..=0x1D1EA
            | 0x1D2C0..=0x1D2D3
            | 0x1D2E0..=0x1D2F3
            | 0x1D300..=0x1D356
            | 0x1D360..=0x1D378
            | 0x1D400..=0x1D454
            | 0x1D456..=0x1D49C
            | 0x1D49E..=0x1D49F
            | 0x1D4A2
            | 0x1D4A5..=0x1D4A6
            | 0x1D4A9..=0x1D4AC
            | 0x1D4AE..=0x1D4B9
            | 0x1D4BB
            | 0x1D4BD..=0x1D4C3
            | 0x1D4C5..=0x1D505
            | 0x1D507..=0x1D50A
            | 0x1D50D..=0x1D514
            | 0x1D516..=0x1D51C
            | 0x1D51E..=0x1D539
            | 0x1D53B..=0x1D53E
            | 0x1D540..=0x1D544
            | 0x1D546
            | 0x1D54A..=0x1D550
            | 0x1D552..=0x1D6A5
            | 0x1D6A8..=0x1D7CB
            | 0x1D7CE..=0x1D7FF
            | 0x1EC71..=0x1ECB4
            | 0x1ED01..=0x1ED3D
            | 0x1F000..=0x1F02B
            | 0x1F030..=0x1F093
            | 0x1F0A0..=0x1F0AE
            | 0x1F0B1..=0x1F0BF
            | 0x1F0C1..=0x1F0CF
            | 0x1F0D1..=0x1F0F5
            | 0x1F100..=0x1F1AD
            | 0x1F1E6..=0x1F202
            | 0x1F210..=0x1F23B
            | 0x1F240..=0x1F248
            | 0x1F250..=0x1F251
            | 0x1F260..=0x1F265
            | 0x1F300..=0x1F6D8
            | 0x1F6DC..=0x1F6EC
            | 0x1F6F0..=0x1F6FC
            | 0x1F700..=0x1F7D9
            | 0x1F7E0..=0x1F7EB
            | 0x1F7F0
            | 0x1F800..=0x1F80B
            | 0x1F810..=0x1F847
            | 0x1F850..=0x1F859
            | 0x1F860..=0x1F887
            | 0x1F890..=0x1F8AD
            | 0x1F8B0..=0x1F8BB
            | 0x1F8C0..=0x1F8C1
            | 0x1F8D0..=0x1F8D8
            | 0x1F900..=0x1FA57
            | 0x1FA60..=0x1FA6D
            | 0x1FA70..=0x1FA7C
            | 0x1FA80..=0x1FA8A
            | 0x1FA8E..=0x1FAC6
            | 0x1FAC8
            | 0x1FACD..=0x1FADC
            | 0x1FADF..=0x1FAEA
            | 0x1FAEF..=0x1FAF8
            | 0x1FB00..=0x1FB92
            | 0x1FB94..=0x1FBFA
            | 0xE0001
            | 0xE0020..=0xE007F
            | 0xE0100..=0xE01EF
    )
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
        "ab" => b"ABK ",
        "af" => b"AFK ",
        "ak" => b"AKA ",
        "am" => b"AMH ",
        "ar" => b"ARA ",
        "as" => b"ASM ",
        "ast" => b"AST ",
        "az" => b"AZE ",
        "ba" => b"BSH ",
        "be" => b"BEL ",
        "bg" => b"BGR ",
        "bn" => b"BEN ",
        "bo" => b"TIB ",
        "br" => b"BRE ",
        "bs" => b"BOS ",
        "ca" => b"CAT ",
        "ce" => b"CHE ",
        "co" => b"COS ",
        "crh" => b"CRT ",
        "cs" => b"CSY ",
        "cu" => b"CSL ",
        "cv" => b"CHU ",
        "cy" => b"WEL ",
        "da" => b"DAN ",
        "de" => b"DEU ",
        "dsb" => b"LSB ",
        "dv" => b"DIV ",
        "dz" => b"DZN ",
        "ee" => b"EWE ",
        "el" => b"ELL ",
        "en" => b"ENG ",
        "eo" => b"NTO ",
        "es" => b"ESP ",
        "et" => b"ETI ",
        "eu" => b"EUQ ",
        "fa" => b"FAR ",
        "ff" => b"FUL ",
        "fi" => b"FIN ",
        "fil" | "tl" => b"PIL ",
        "fo" => b"FOS ",
        "fr" => b"FRA ",
        "fy" => b"FRI ",
        "ga" => b"IRI ",
        "gag" => b"GAG ",
        "gd" => b"GAE ",
        "gl" => b"GAL ",
        "gn" => b"GUA ",
        "gu" => b"GUJ ",
        "gv" => b"MNX ",
        "ha" => b"HAU ",
        "haw" => b"HAW ",
        "he" | "iw" => b"IWR ",
        "hi" => b"HIN ",
        "hr" => b"HRV ",
        "hsb" => b"USB ",
        "hu" => b"HUN ",
        "hy" => b"HYE ",
        "id" | "in" => b"IND ",
        "ig" => b"IGB ",
        "is" => b"ISL ",
        "it" => b"ITA ",
        "iu" => b"INU ",
        "ja" => b"JAN ",
        "jv" => b"JAV ",
        "ka" => b"KAT ",
        "kab" => b"KAB ",
        "kk" => b"KAZ ",
        "kl" => b"GRN ",
        "km" => b"KHM ",
        "kn" => b"KAN ",
        "ko" => b"KOR ",
        "kok" => b"KOK ",
        "ks" => b"KSH ",
        "ku" | "ckb" => b"KUR ",
        "kv" => b"KOM ",
        "kw" => b"COR ",
        "ky" => b"KIR ",
        "la" => b"LAT ",
        "lb" => b"LTZ ",
        "lg" => b"LUG ",
        "ln" => b"LIN ",
        "lo" => b"LAO ",
        "lt" => b"LTH ",
        "lv" => b"LVI ",
        "mai" => b"MTH ",
        "mg" => b"MLG ",
        "mi" => b"MRI ",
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
        "nv" => b"NAV ",
        "ny" => b"CHI ",
        "oc" => b"OCI ",
        "om" => b"ORO ",
        "or" => b"ORI ",
        "os" => b"OSS ",
        "pa" => b"PAN ",
        "pl" => b"PLK ",
        "ps" => b"PAS ",
        "pt" => b"PTG ",
        "rm" => b"RMS ",
        "rn" => b"RUN ",
        "ro" => b"ROM ",
        "ru" => b"RUS ",
        "rw" => b"RUA ",
        "sa" => b"SAN ",
        "sah" => b"YAK ",
        "sc" => b"SRD ",
        "sd" => b"SND ",
        "se" => b"NSM ",
        "si" => b"SNH ",
        "sk" => b"SKY ",
        "sl" => b"SLV ",
        "sm" => b"SMO ",
        "sma" => b"SSM ",
        "smj" => b"LSM ",
        "smn" => b"ISM ",
        "sms" => b"SKS ",
        "so" => b"SML ",
        "sq" => b"SQI ",
        "sr" => b"SRB ",
        "st" => b"SOT ",
        "su" => b"SUN ",
        "sv" => b"SVE ",
        "sw" => b"SWK ",
        "ta" => b"TAM ",
        "te" => b"TEL ",
        "tg" => b"TAJ ",
        "th" => b"THA ",
        "ti" => b"TGY ",
        "tk" => b"TKM ",
        "tn" => b"TNA ",
        "to" => b"TGN ",
        "tr" => b"TRK ",
        "tt" => b"TAT ",
        "ug" => b"UYG ",
        "uk" => b"UKR ",
        "ur" => b"URD ",
        "uz" => b"UZB ",
        "vi" => b"VIT ",
        "wo" => b"WLF ",
        "xh" => b"XHS ",
        "yi" => b"JII ",
        "yo" => b"YBA ",
        "zu" => b"ZUL ",
        _ => return None,
    };
    Some(Tag::new(tag))
}
