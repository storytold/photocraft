//! Font database: bundled fonts (always available, also on the web), the optional craft-fonts
//! fonts of every script ([`crate::craft_fonts`], when built with `CRAFT_FONTS_DIR`), optional
//! installed fonts read from the craft font Catalog ([`catalog`]), user-registered font data, and
//! PostScript-name lookup for PSD import.

use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashSet;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use craft_font_catalog::{Catalog, FontEnv, Limits, Os, Source};
use craft_font_manager::axes::{FontAxis, NamedInstance, read_axes, read_named_instances};
use parley::FontContext;
use parley::fontique::{
    Blob, Collection, CollectionOptions, FamilyInfo, FontInfo, FontInfoOverride, FontStyle, FontWeight, FontWidth, GenericFamily, SourceCache,
};
use photocraft_doc::TextLayer;
use photocraft_doc::text::Caps;
use skrifa::raw::{FileRef, TableProvider, types::Tag};
use skrifa::{MetadataProvider, charmap::MapVariant, string::StringId};

/// Family used when a style names no family or an unknown one.
pub const DEFAULT_FAMILY: &str = "Inter";
/// Bundled monospace family.
pub const MONO_FAMILY: &str = "JetBrains Mono";

/// An `assets/fonts` file as deflated by build.rs.
macro_rules! bundled_font {
    ($file:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/fonts/", $file, ".deflate"))
    };
}

// The font files are embedded once, here. The UI (`ui-egui` theme) uses these same statics:
// a second `include_bytes!` of the same file elsewhere put a second 1.5 MB copy into the wasm.
// They are stored deflated by build.rs (0.73 MB instead of 1.5 MB: the web build's 24 MiB size
// gate, packaging/web/package.sh) and inflated on first use, once per process.
pub static INTER_REGULAR: LazyLock<Vec<u8>> = LazyLock::new(|| inflate_font(bundled_font!("Inter-Regular.ttf")));
pub static INTER_MEDIUM: LazyLock<Vec<u8>> = LazyLock::new(|| inflate_font(bundled_font!("Inter-Medium.ttf")));
pub static INTER_SEMIBOLD: LazyLock<Vec<u8>> = LazyLock::new(|| inflate_font(bundled_font!("Inter-SemiBold.ttf")));
pub static JETBRAINS_MONO_REGULAR: LazyLock<Vec<u8>> = LazyLock::new(|| inflate_font(bundled_font!("JetBrainsMono-Regular.ttf")));

/// Fonts shipped with PhotoCraft (OFL; licences in `assets/fonts`).
pub static BUNDLED: [(&str, &LazyLock<Vec<u8>>); 4] = [
    ("Inter-Regular.ttf", &INTER_REGULAR),
    ("Inter-Medium.ttf", &INTER_MEDIUM),
    ("Inter-SemiBold.ttf", &INTER_SEMIBOLD),
    ("JetBrainsMono-Regular.ttf", &JETBRAINS_MONO_REGULAR),
];

/// Inflated fonts are bounded (the largest is 0.42 MB), so corrupt data can't exhaust memory.
const MAX_BUNDLED_FONT_BYTES: u64 = 16 << 20;

/// Inflate a bundled font. Data that doesn't inflate gives no font (empty bytes, which every
/// consumer skips), never a panic; `bundled_fonts_inflate_to_their_files` keeps it from happening.
fn inflate_font(deflated: &[u8]) -> Vec<u8> {
    use std::io::Read as _;
    let mut out = Vec::new();
    match flate2::read::DeflateDecoder::new(deflated).take(MAX_BUNDLED_FONT_BYTES + 1).read_to_end(&mut out) {
        Ok(_) if out.len() as u64 <= MAX_BUNDLED_FONT_BYTES => out,
        _ => Vec::new(),
    }
}

/// Families tried (if installed) after the requested one, for missing glyphs. The Southeast Asian
/// and CJK families ([`THAI_FAMILIES`], [`KHMER_FAMILIES`], [`LAO_FAMILIES`], [`MYANMAR_FAMILIES`],
/// [`INDIC_FAMILIES`], [`crate::cjk::families`]) go between these two lists, in the UI locale's script order.
const FALLBACK_CANDIDATES: &[&str] = &["Noto Sans", "Segoe UI", "DejaVu Sans", "Geeza Pro", "Arial Hebrew", "Noto Sans Arabic", "Noto Sans Hebrew"];
/// Thai-capable families: Windows (Leelawadee UI since Windows 8; Tahoma and Leelawadee on
/// older systems), macOS (Thonburi, Sukhumvit Set) and Linux (Noto). Text in a font without Thai
/// glyphs falls back to these, as with Photoshop's missing glyph protection (#1909).
pub const THAI_FAMILIES: &[&str] =
    &["Leelawadee UI", "Leelawadee", "Tahoma", "Thonburi", "Sukhumvit Set", "Noto Sans Thai", "Noto Sans Thai Looped", "Noto Sans Thai UI"];
/// Khmer-capable families: macOS (Khmer Sangam MN, Khmer MN), Windows (`Khmer UI` on 8; from 8.1
/// `Leelawadee UI` in [`THAI_FAMILIES`] covers Khmer too) and Linux (Noto). Khmer in a font without
/// Khmer glyphs had no candidate to fall back to and drew .notdef boxes (#218).
pub const KHMER_FAMILIES: &[&str] = &["Khmer Sangam MN", "Khmer MN", "Khmer UI", "Noto Sans Khmer"];
/// Lao-capable families: macOS (Lao Sangam MN, Lao MN), Windows (`Lao UI` on 8; `Leelawadee UI` in
/// [`THAI_FAMILIES`] from 8.1) and Linux (Noto, static and looped forms).
pub const LAO_FAMILIES: &[&str] = &["Lao Sangam MN", "Lao MN", "Lao UI", "Noto Sans Lao", "Noto Sans Lao Looped"];
/// Myanmar/Burmese-capable families: macOS (Myanmar Sangam MN, Myanmar MN), Windows (Myanmar Text)
/// and Linux (Noto).
pub const MYANMAR_FAMILIES: &[&str] = &["Myanmar Sangam MN", "Myanmar MN", "Myanmar Text", "Noto Sans Myanmar"];
/// Georgian-capable families: craft-fonts and Linux (Noto), Windows (Sylfaen), macOS (".SF Georgian",
/// a hidden system face). Georgian in a font without Mkhedruli glyphs falls back to these.
pub const GEORGIAN_FAMILIES: &[&str] = &["Noto Sans Georgian", "Noto Serif Georgian", "Sylfaen", ".SF Georgian"];
/// Ethiopic-capable families: Linux (Noto, and SIL's Abyssinica from `fonts-sil-abyssinica`), macOS
/// ("Kefa III" on current releases, "Kefa" on older ones) and Windows (Ebrima from Windows 8, Nyala
/// before it). Ethiopic in a font without Ge'ez
/// glyphs had no candidate to fall back to and drew .notdef boxes (#18046).
pub const ETHIOPIC_FAMILIES: &[&str] = &["Noto Sans Ethiopic", "Noto Serif Ethiopic", "Abyssinica SIL", "Kefa III", "Kefa", "Ebrima", "Nyala"];
/// Indic-script families for document text. Windows has `Nirmala UI` for all nine scripts (from
/// Windows 8); macOS has the Kohinoor and Sangam MN families; Linux has Noto Sans. Indic text in a
/// font without these glyphs had no candidate to fall back to and drew .notdef boxes (#218).
pub const DEVANAGARI_FAMILIES: &[&str] = &["Nirmala UI", "Kohinoor Devanagari", "Devanagari Sangam MN", "Noto Sans Devanagari", "Noto Sans Devanagari UI"];
/// Bengali-capable families (see [`DEVANAGARI_FAMILIES`]).
pub const BENGALI_FAMILIES: &[&str] = &["Nirmala UI", "Kohinoor Bangla", "Bangla Sangam MN", "Noto Sans Bengali", "Noto Sans Bengali UI"];
/// Gurmukhi-capable families (see [`DEVANAGARI_FAMILIES`]).
pub const GURMUKHI_FAMILIES: &[&str] = &["Nirmala UI", "Gurmukhi Sangam MN", "Noto Sans Gurmukhi", "Noto Sans Gurmukhi UI"];
/// Gujarati-capable families (see [`DEVANAGARI_FAMILIES`]).
pub const GUJARATI_FAMILIES: &[&str] = &["Nirmala UI", "Kohinoor Gujarati", "Gujarati Sangam MN", "Noto Sans Gujarati", "Noto Sans Gujarati UI"];
/// Tamil-capable families (see [`DEVANAGARI_FAMILIES`]).
pub const TAMIL_FAMILIES: &[&str] = &["Nirmala UI", "Tamil Sangam MN", "Noto Sans Tamil", "Noto Sans Tamil UI"];
/// Telugu-capable families (see [`DEVANAGARI_FAMILIES`]).
pub const TELUGU_FAMILIES: &[&str] = &["Nirmala UI", "Kohinoor Telugu", "Telugu Sangam MN", "Noto Sans Telugu", "Noto Sans Telugu UI"];
/// Kannada-capable families (see [`DEVANAGARI_FAMILIES`]).
pub const KANNADA_FAMILIES: &[&str] = &["Nirmala UI", "Kannada Sangam MN", "Noto Sans Kannada", "Noto Sans Kannada UI"];
/// Malayalam-capable families (see [`DEVANAGARI_FAMILIES`]).
pub const MALAYALAM_FAMILIES: &[&str] = &["Nirmala UI", "Malayalam Sangam MN", "Noto Sans Malayalam", "Noto Sans Malayalam UI"];
/// Sinhala-capable families (see [`DEVANAGARI_FAMILIES`]).
pub const SINHALA_FAMILIES: &[&str] = &["Nirmala UI", "Sinhala Sangam MN", "Noto Sans Sinhala", "Noto Sans Sinhala UI"];
/// All Indic-script families, in the order they join the fallback candidates.
pub const INDIC_FAMILIES: &[&[&str]] = &[
    DEVANAGARI_FAMILIES,
    BENGALI_FAMILIES,
    GURMUKHI_FAMILIES,
    GUJARATI_FAMILIES,
    TAMIL_FAMILIES,
    TELUGU_FAMILIES,
    KANNADA_FAMILIES,
    MALAYALAM_FAMILIES,
    SINHALA_FAMILIES,
];
/// Symbol and math families for signs no text face has, such as ⌖ (U+2316) and ⤒ (U+2912):
/// Windows (Segoe UI Symbol), macOS (Apple Symbols) and Linux (Noto, under the name fontconfig
/// gives, "Noto Sans Symbols 2", and the "Noto Sans Symbols2" some packages use). They come after
/// every other candidate, the emoji fonts included, so they only draw what those lack and an emoji
/// keeps its colour face (#8689, as storytold/figcraft#1163).
pub const SYMBOL_FAMILIES: &[&str] = &["Segoe UI Symbol", "Apple Symbols", "Noto Sans Symbols", "Noto Sans Symbols 2", "Noto Sans Symbols2", "Noto Sans Math"];
/// Broad-coverage and emoji fonts, tried after the CJK script fonts so shared Han characters get
/// the locale's forms instead of Arial Unicode's.
const FALLBACK_LAST: &[&str] = &["Arial Unicode MS", "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"];

/// Every fallback family candidate, CJK ordered for `order` (see [`crate::cjk::script_order`]),
/// with the [`SYMBOL_FAMILIES`] last.
pub fn fallback_candidates(order: &[crate::cjk::CjkScript; 4]) -> Vec<&'static str> {
    let mut v = FALLBACK_CANDIDATES.to_vec();
    v.extend_from_slice(THAI_FAMILIES);
    v.extend_from_slice(KHMER_FAMILIES);
    v.extend_from_slice(LAO_FAMILIES);
    v.extend_from_slice(MYANMAR_FAMILIES);
    v.extend_from_slice(GEORGIAN_FAMILIES);
    v.extend_from_slice(ETHIOPIC_FAMILIES);
    for fams in INDIC_FAMILIES {
        for f in *fams {
            // Nirmala UI covers all nine scripts and is listed by each; probe it once.
            if !v.contains(f) {
                v.push(f);
            }
        }
    }
    for s in order {
        // craft-fonts' Japanese fonts (if built in) go ahead of the installed Japanese fonts, in
        // the Japanese slot of the locale order, so shared Han keeps the locale's forms.
        if *s == crate::cjk::CjkScript::Japanese {
            v.extend(crate::craft_fonts::japanese_families());
        }
        v.extend_from_slice(crate::cjk::families(*s));
    }
    v.extend_from_slice(FALLBACK_LAST);
    v.extend_from_slice(SYMBOL_FAMILIES);
    v
}

/// Bumped whenever font data is registered: fonts can arrive after start (the web build fetches
/// served fonts on demand, [`crate::served`]), so lists derived from the database, such as font
/// menus, compare it to know when to refresh.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Changes whenever font data is registered in any [`FontDb`].
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// Bumped only by the [`FontDb`] of [`crate::shared`], so caches of the shared engine's fonts
/// aren't invalidated by unrelated databases (a document's own engine, a test's throwaway one).
static SHARED_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Changes whenever font data is registered in the shared engine's [`FontDb`] ([`crate::shared`]).
/// Font menus key their caches on this, not [`generation`].
pub fn shared_generation() -> u64 {
    SHARED_GENERATION.load(Ordering::Relaxed)
}

/// One face in the database (for font menus).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceInfo {
    pub family: String,
    /// OpenType typographic subfamily (name 17), or legacy subfamily (name 2).
    pub style: String,
    /// Stable face identity, including faces that share the same CSS attributes.
    pub postscript_name: Option<String>,
    /// CSS weight (100–900); variable fonts report their default.
    pub weight: f32,
    pub italic: bool,
    /// Variation axes: (tag, min, default, max).
    pub axes: Vec<(String, f32, f32, f32)>,
    /// The same axes as the Character controls take them (tag, name, range, hidden); empty for a static face.
    pub font_axes: Vec<FontAxis>,
    /// The named instances of a variable face, in font order.
    pub instances: Vec<NamedInstance>,
    /// Each named instance's PostScript name, in the same order ([`instance_postscript_names`]); `None` for an
    /// instance that has none and whose subfamily name gives none to derive.
    pub instance_postscript_names: Vec<Option<String>>,
}

impl FaceInfo {
    /// Whether the face has this weight and slant: as its own, or on a variable face's weight axis.
    fn spans(&self, weight: u16, italic: bool) -> bool {
        let on_axis = || self.axes.iter().any(|(tag, min, _, max)| tag == "wght" && (*min..=*max).contains(&f32::from(weight)));
        self.italic == italic && (self.weight.round() as u16 == weight || on_axis())
    }

    /// Whether `ps` is the face's own PostScript name or that of one of its named instances.
    pub(crate) fn has_postscript_name(&self, ps: &str) -> bool {
        self.postscript_name.as_deref() == Some(ps) || self.instance_postscript_names.iter().flatten().any(|n| n == ps)
    }
}

/// Result of a PostScript-name lookup.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedFont {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    /// True when the exact face was found; false for a heuristic family guess.
    pub exact: bool,
}

/// A contiguous byte range of a text layer whose requested run font lacks a glyph,
/// together with the fallback face that renders it (or `None` when no fallback covers it
/// and it draws as `.notdef`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingGlyphRun {
    /// Byte range in [`TextLayer::text`].
    pub range: Range<usize>,
    /// The requested font family of the run (or [`DEFAULT_FAMILY`] when empty).
    pub requested_font: String,
    /// The fallback family that covers this range, or `None` when drawn as `.notdef`.
    pub fallback_family: Option<String>,
    /// The PostScript name of the resolved fallback face, if any.
    pub fallback_postscript_name: Option<String>,
}

/// A named instance of a variable face, as a style name finds it ([`FontDb::named_style_instance`]).
#[derive(Clone, Debug, PartialEq)]
pub struct StyleInstance {
    pub weight: u16,
    pub italic: bool,
    /// The instance's value on a width axis, if the face has one.
    pub width: Option<f32>,
    /// The instance's value on a slant axis, unless it is upright.
    pub slant: Option<f32>,
}

pub struct FontDb {
    pub(crate) fcx: FontContext,
    system_loaded: bool,
    /// PostScript name → (family, weight, italic), filled lazily.
    ps_cache: HashMap<String, Option<ResolvedFont>>,
    fallbacks: Vec<String>,
    /// Preferences ▸ Type ▸ Missing Glyph Protection: route glyphs the chosen face lacks through
    /// [`Self::fallback_stack`] (#1909). Off, only the default family shapes the text.
    missing_glyph_protection: bool,
    face_cache: HashMap<String, Vec<FaceInfo>>,
    /// Answers of [`Self::family_draws_face`] by (family, PostScript name, weight, italic): the
    /// type controls ask on every frame. Cleared with `face_cache`.
    draws_cache: HashMap<(String, String, u16, bool), bool>,
    pub(crate) match_cache: Option<Box<crate::match_font::MatchCache>>,
    /// Each family's [`crate::FamilyTraits`] (font menu filters), filled lazily; `None` for a
    /// family whose fonts can't be read.
    traits_cache: HashMap<String, Option<crate::FamilyTraits>>,
    face_aliases: HashMap<(String, usize, bool), String>,
    /// This is the shared engine's database: registrations also move [`shared_generation`].
    shared: bool,
    /// The installed font files known, registered or [waiting](Self::waiting), by [`file_key`].
    #[cfg(not(target_arch = "wasm32"))]
    installed: HashSet<std::path::PathBuf>,
    /// The installed fonts known by name whose files are not registered yet.
    #[cfg(not(target_arch = "wasm32"))]
    waiting: waiting::WaitingFonts,
    /// The Catalog to read the rest of the installed fonts from ([`Self::ask_font_service`]), while
    /// only those of the [`folder_catalog`] were read.
    #[cfg(not(target_arch = "wasm32"))]
    unasked: Option<Arc<Catalog>>,
    /// The [`Catalog::generation`] the installed fonts were last read at.
    #[cfg(not(target_arch = "wasm32"))]
    catalog_seen: u64,
}

/// Installed fonts the [`catalog`] lists that a [`FontDb`] hasn't registered yet
/// ([`FontDb::installed_update`]), for [`FontDb::apply_installed`].
#[cfg(not(target_arch = "wasm32"))]
pub struct InstalledUpdate {
    generation: u64,
    /// ([`file_key`], path) of each new file.
    files: Vec<(std::path::PathBuf, std::path::PathBuf)>,
    /// New faces without a file (a suitcase font).
    unfiled: Vec<craft_font_catalog::FaceInfo>,
    /// The families text lays out differently with once the update is applied: those of the new
    /// faces (legacy names too, as PSD files give them) and those removed.
    pub families: Vec<String>,
}

/// Check the glyphs for a cluster after the same offset-preserving casing that layout applies.
fn covers_grapheme(grapheme: &str, uppercase: bool, nominal: impl Fn(char) -> bool, variant: impl Fn(char, char) -> Option<MapVariant>) -> bool {
    covers_grapheme_inner(grapheme, uppercase, false, nominal, variant)
}

/// Like [`covers_grapheme`], with optional exemption of invisible joiners (U+200C, U+200D, U+2060)
/// for missing-glyph diagnostics where joiners carry no ink of their own.
fn covers_grapheme_inner(
    grapheme: &str,
    uppercase: bool,
    skip_joiners: bool,
    nominal: impl Fn(char) -> bool,
    variant: impl Fn(char, char) -> Option<MapVariant>,
) -> bool {
    let covered = |ch, selector: Option<char>| {
        let Some(selector) = selector else { return nominal(ch) };
        match variant(ch, selector) {
            Some(MapVariant::UseDefault) => nominal(ch),
            Some(MapVariant::Variant(glyph)) => glyph.to_u32() != 0,
            None => nominal(ch) && nominal(selector),
        }
    };
    let mut chars = grapheme.chars().peekable();
    while let Some(ch) = chars.next() {
        if skip_joiners && crate::layout::lines::invisible_joiner(ch) {
            continue;
        }
        let selector = chars.next_if(|&next| matches!(next, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}'));
        let mapped = uppercase.then(|| ch.to_uppercase()).filter(|upper| upper.clone().map(char::len_utf8).sum::<usize>() == ch.len_utf8());
        let supported = if let Some(upper) = mapped {
            // After an expansion the selector follows the last character, just as in layout.
            let count = upper.clone().count();
            upper.enumerate().all(|(i, ch)| covered(ch, selector.filter(|_| i + 1 == count)))
        } else {
            covered(ch, selector)
        };
        if !supported {
            return false;
        }
    }
    true
}

/// Splits `text` into extended grapheme cluster byte spans `(start, end)`.
/// Groups combining marks (`Extend`, `SpacingMark`), variation selectors (`Extend`),
/// `ZWJ` sequences, and `\r\n` pairs so [`covers_grapheme`] sees complete clusters.
/// Control characters end their own span (except `\r\n`) so following combining marks
/// are handled independently.
fn grapheme_spans(text: &str) -> Vec<(usize, usize)> {
    use icu_properties::CodePointMapData;
    use icu_properties::props::GraphemeClusterBreak as G;

    let gcb = CodePointMapData::<G>::new();
    let mut spans = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, first)) = chars.next() {
        let mut end = start + first.len_utf8();
        let mut prev_class = gcb.get(first);
        if first == '\r' && chars.peek().is_some_and(|&(_, next)| next == '\n') {
            if let Some((ni, next)) = chars.next() {
                end = ni + next.len_utf8();
            }
            spans.push((start, end));
            continue;
        }
        if first.is_control() {
            spans.push((start, end));
            continue;
        }
        while let Some(&(ni, next)) = chars.peek() {
            let next_class = gcb.get(next);
            let joins = matches!(next_class, G::Extend | G::SpacingMark | G::ZWJ) || (prev_class == G::ZWJ && !next.is_control());
            if !joins {
                break;
            }
            chars.next();
            end = ni + next.len_utf8();
            prev_class = next_class;
        }
        spans.push((start, end));
    }
    spans
}

impl Default for FontDb {
    fn default() -> Self {
        Self::new()
    }
}

impl FontDb {
    /// Bundled fonts only (deterministic: used by tests and the web build).
    pub fn new() -> Self {
        let collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
        let mut db = FontDb {
            fcx: FontContext { collection, source_cache: SourceCache::default() },
            system_loaded: false,
            ps_cache: HashMap::new(),
            fallbacks: Vec::new(),
            missing_glyph_protection: true,
            face_cache: HashMap::new(),
            draws_cache: HashMap::new(),
            match_cache: None,
            traits_cache: HashMap::new(),
            face_aliases: HashMap::new(),
            shared: false,
            #[cfg(not(target_arch = "wasm32"))]
            installed: HashSet::new(),
            #[cfg(not(target_arch = "wasm32"))]
            waiting: waiting::WaitingFonts::default(),
            #[cfg(not(target_arch = "wasm32"))]
            unasked: None,
            #[cfg(not(target_arch = "wasm32"))]
            catalog_seen: 0,
        };
        for (_, bytes) in BUNDLED {
            db.register_static_font(bytes.as_slice());
        }
        // The optional craft-fonts (empty unless built with CRAFT_FONTS_DIR; always empty on
        // wasm32), every script, before any system font.
        db.register_craft_fonts(crate::craft_fonts::CRAFT_FONTS);
        db.refresh_generics();
        db
    }

    /// Registers craft-fonts manifest entries of every script. A single-face file registers under
    /// its manifest family, whatever family its `name` table gives. Each face of a collection
    /// (TTC/OTC) keeps the family its `name` table gives.
    fn register_craft_fonts(&mut self, fonts: &[crate::CraftFont]) {
        for f in fonts {
            let family = (face_count(f.bytes) == 1).then_some(f.family);
            self.register_blob(Blob::new(Arc::new(f.bytes)), family);
        }
    }

    /// Bundled fonts plus the fonts installed on this machine (no-op on the web).
    pub fn with_system_fonts() -> Self {
        let mut db = Self::new();
        db.load_system_fonts();
        db
    }

    /// Takes in the installed fonts by name; a family's files are registered when the family is
    /// first asked for ([`Self::register_waiting`]).
    ///
    /// The fonts come from the [`installed_catalog`] (its first scan finishes here). On Windows,
    /// where that scan spends most of its time asking DirectWrite and GDI for their files, a
    /// process whose Catalog has not been scanned reads the font folders and the registry's list
    /// first, and the rest once a text needs it ([`Self::ask_font_service`]): a command that draws
    /// one text in an installed font never waits for the font service (#27729).
    pub fn load_system_fonts(&mut self) {
        if self.system_loaded {
            return;
        }
        self.system_loaded = true;
        #[cfg(not(target_arch = "wasm32"))]
        {
            // PingFang (the macOS Chinese UI font) lives outside the font folders: the Catalog
            // lists it only once added, so the picker shows it too.
            if cfg!(target_os = "macos")
                && let Some(path) = crate::cjk::mac_pingfang()
            {
                let _ = installed_catalog().add_file(&path, Source::App, &Limits::default());
            }
            if cfg!(windows) && !CATALOG_STARTED.load(Ordering::Relaxed) && installed_catalog().generation() == 0 {
                self.load_folder_fonts(folder_catalog(), Arc::clone(installed_catalog()));
            } else {
                self.load_installed(installed_catalog());
            }
        }
    }

    /// [`Self::load_installed`] from the fonts in the font `folders`, before the font service is
    /// asked through `all`.
    #[cfg(not(target_arch = "wasm32"))]
    fn load_folder_fonts(&mut self, folders: &Catalog, all: Arc<Catalog>) {
        self.load_installed(folders);
        // The generations compared from here on are those of `all`, which was not read.
        self.catalog_seen = 0;
        self.unasked = Some(all);
    }

    /// Takes in the installed fonts only the font service knows (fonts a font manager or a Store app
    /// activates from its own folder), if they weren't yet. Everything the folders can't answer for
    /// certain comes here first: a family or face they lack, a character the default family lacks,
    /// and lists of families or faces. Whether it asked, so the caller looks again.
    pub(crate) fn ask_font_service(&mut self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(all) = self.unasked.take() {
            // The files not registered yet are grouped anew, so a family's files from both sources
            // register in the Catalog's order.
            for path in self.waiting.files() {
                self.installed.remove(&file_key(path));
            }
            self.load_installed(&all);
            self.fonts_changed();
            return true;
        }
        false
    }

    /// Moves the generations that layouts and font lists are cached under.
    fn fonts_changed(&self) {
        GENERATION.fetch_add(1, Ordering::Relaxed);
        if self.shared {
            SHARED_GENERATION.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Takes in the installed fonts of `catalog` (waits for its first scan).
    #[cfg(not(target_arch = "wasm32"))]
    fn load_installed(&mut self, catalog: &Catalog) {
        // After the first scan, so the faces read below are of this generation or newer.
        let _ = catalog.faces();
        self.catalog_seen = catalog.generation();
        let faces = catalog.faces();
        let files = new_font_files(faces.iter().filter(|f| is_installed_face(f)), &mut self.installed);
        // With the versions the Catalog lists once: registering a file adds every face in it.
        self.waiting = waiting::WaitingFonts::new(files, &catalog.faces_with_versions());
        // Faces without a file (a suitcase font, added bytes) load from the Catalog. The
        // Catalog is the source, so they register without the mirror back into it.
        self.register_unfiled(catalog, faces.iter().filter(|f| is_installed_face(f) && f.path.is_none()));
        self.ps_cache.clear();
        self.face_cache.clear();
        self.draws_cache.clear();
        self.traits_cache.clear();
        self.refresh_generics();
    }

    /// Makes family `name` ready for a lookup in the collection: registers its installed files, asking
    /// the font service when the font folders don't have it. Every lookup goes through here first
    /// ([`Self::family_info`], [`Self::has_family`]).
    fn prepare_family(&mut self, name: &str) {
        self.register_waiting(name);
        #[cfg(not(target_arch = "wasm32"))]
        if self.unasked.is_some() && !name.is_empty() && self.fcx.collection.family_id(name).is_none() {
            self.ask_font_service();
            self.register_waiting(name);
        }
    }

    /// Registers the installed files that hold family `name`, if they still wait. The database
    /// already lists the family, so no cache or generation changes.
    fn register_waiting(&mut self, name: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        for path in self.waiting.take(name) {
            self.register_file(path);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = name;
    }

    /// Registers every installed file that still waits, in the Catalog's order. The database
    /// already lists their families, so no cache or generation changes.
    fn register_all_waiting(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        for path in self.waiting.take_all() {
            self.register_file(path);
        }
    }

    /// Registers one installed font file.
    #[cfg(not(target_arch = "wasm32"))]
    fn register_file(&mut self, path: std::path::PathBuf) {
        // One call per file: fontique's directory scan is much slower on large folders.
        self.fcx.collection.load_fonts_from_paths([path]);
    }

    /// The collection's family `name`, its installed files registered.
    pub(crate) fn family_info(&mut self, name: &str) -> Option<FamilyInfo> {
        self.prepare_family(name);
        self.fcx.collection.family_by_name(name)
    }

    /// Registers what shaping `text` may draw missing characters with: the installed faces of the
    /// default family, which comes first in the [`Self::fallback_stack`], and the rest of the stack
    /// unless every face of the default family has every character (shaping then never gets past it),
    /// or Missing Glyph Protection is off (shaping then uses the default family only).
    pub(crate) fn register_fallbacks_for(&mut self, text: &str) {
        self.register_waiting(DEFAULT_FAMILY);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if !self.missing_glyph_protection {
                return;
            }
            let settled = self.unasked.is_none() && !self.fallbacks.iter().any(|f| self.waiting.lists(f));
            if settled || self.default_family_covers(text) {
                return;
            }
            self.ask_font_service();
            // The service can know more faces of it.
            self.register_waiting(DEFAULT_FAMILY);
            for family in self.fallbacks.clone() {
                self.register_waiting(&family);
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = text;
    }

    /// Whether every face of the default family has a glyph for every character of `text`.
    #[cfg(not(target_arch = "wasm32"))]
    fn default_family_covers(&mut self, text: &str) -> bool {
        let Some(info) = self.fcx.collection.family_by_name(DEFAULT_FAMILY) else { return false };
        info.fonts().iter().all(|face| {
            let Some(data) = face.load(Some(&mut self.fcx.source_cache)) else { return false };
            let Ok(font) = skrifa::FontRef::from_index(data.as_ref(), face.index()) else { return false };
            let cmap = font.charmap();
            text.chars().all(|c| c.is_ascii_control() || cmap.map(c).is_some_and(|g| g.to_u32() != 0))
        })
    }

    /// Registers `faces` (faces without a file) from the bytes `catalog` loads, each blob once.
    #[cfg(not(target_arch = "wasm32"))]
    fn register_unfiled<'a>(&mut self, catalog: &Catalog, faces: impl Iterator<Item = &'a craft_font_catalog::FaceInfo>) {
        let mut loaded = Vec::new();
        let mut seen = HashSet::new();
        for face in faces {
            let Ok(data) = catalog.load(face) else { continue };
            if seen.insert(Arc::as_ptr(&data.bytes).cast::<u8>() as usize) {
                self.register_bytes(Blob::new(Arc::new(data.bytes.to_vec())), None);
            }
            // Kept until the loop ends so a freed buffer's address cannot repeat.
            loaded.push(data);
        }
    }

    /// The installed fonts the [`installed_catalog`] gained since this database read them (a family the
    /// launcher installed while the app runs), or `None` when it has none or never read them.
    /// Fonts removed from the system stay registered until the next start; their families are in
    /// [`InstalledUpdate::families`] all the same.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn installed_update(&self) -> Option<InstalledUpdate> {
        if !self.system_loaded {
            return None;
        }
        self.installed_update_in(installed_catalog())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn installed_update_in(&self, catalog: &Catalog) -> Option<InstalledUpdate> {
        if !self.system_loaded || catalog.generation() == self.catalog_seen {
            return None;
        }
        let changes = catalog.changes_since(self.catalog_seen);
        // `full`: the catalog no longer knows what changed, so every installed face is checked.
        let wanted: Option<HashSet<String>> = (!changes.full).then(|| changes.added.iter().chain(&changes.changed).map(|f| f.to_lowercase()).collect());
        let added: HashSet<String> = changes.added.iter().map(|f| f.to_lowercase()).collect();
        let mut update = InstalledUpdate { generation: changes.generation, files: Vec::new(), unfiled: Vec::new(), families: changes.removed };
        let mut new_keys = HashSet::new();
        for face in catalog.faces().iter().filter(|f| is_installed_face(f)) {
            let family = face.family.to_lowercase();
            if wanted.as_ref().is_some_and(|w| !w.contains(&family)) {
                continue;
            }
            let new = match &face.path {
                Some(path) if is_private_font_path(path) => false,
                Some(path) => {
                    let key = file_key(path);
                    let new = !self.installed.contains(&key);
                    if new && new_keys.insert(key.clone()) {
                        update.files.push((key, path.clone()));
                    }
                    new
                }
                // Only a family new to the catalog: a changed one has its unfiled faces registered.
                None => {
                    let new = added.contains(&family);
                    if new {
                        update.unfiled.push(face.clone());
                    }
                    new
                }
            };
            if new {
                for name in std::iter::once(&face.family).chain(&face.legacy_family) {
                    if !update.families.contains(name) {
                        update.families.push(name.clone());
                    }
                }
            }
        }
        Some(update)
    }

    /// Registers what [`Self::installed_update`] found.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn apply_installed(&mut self, update: InstalledUpdate) {
        self.apply_installed_in(installed_catalog(), update);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn apply_installed_in(&mut self, catalog: &Catalog, update: InstalledUpdate) {
        self.catalog_seen = self.catalog_seen.max(update.generation);
        // Read since generation 0, the update holds what the font service knows too.
        self.unasked = None;
        if update.files.is_empty() && update.unfiled.is_empty() {
            return;
        }
        // The files a family already had come before its new ones.
        for family in &update.families {
            self.register_waiting(family);
        }
        for (key, path) in update.files {
            self.register_file(path);
            self.installed.insert(key);
        }
        self.register_unfiled(catalog, update.unfiled.iter());
        self.ps_cache.clear();
        self.face_cache.clear();
        self.draws_cache.clear();
        self.traits_cache.clear();
        self.refresh_generics();
        self.fonts_changed();
    }

    /// Registers font data (TTF/OTF, or every face of a TTC/OTC). Returns the family names added.
    pub fn register_font_data(&mut self, bytes: Vec<u8>) -> Vec<String> {
        self.register_blob(Blob::new(Arc::new(bytes)), None)
    }

    /// [`Self::register_font_data`] with the family name overridden, so an embedded subset can be
    /// registered under a name that cannot shadow an installed full family. Returns the names added.
    pub fn register_font_data_as(&mut self, bytes: Vec<u8>, family: &str) -> Vec<String> {
        self.register_blob(Blob::new(Arc::new(bytes)), Some(family))
    }

    /// Registers embedded font data without copying it.
    fn register_static_font(&mut self, bytes: &'static [u8]) -> Vec<String> {
        self.register_blob(Blob::new(Arc::new(bytes)), None)
    }

    /// Registers every face in `blob`, under `family` when given, else under the family each
    /// face's `name` table gives.
    fn register_blob(&mut self, blob: Blob<u8>, family: Option<&str>) -> Vec<String> {
        // The shared database is the one the picker lists: what it registers (served fonts, a
        // document's embedded fonts) joins the Catalog too.
        let mirrored = self.shared.then(|| blob.clone());
        let names = self.register_bytes(blob, family);
        if let Some(blob) = mirrored
            && !names.is_empty()
        {
            let _ = catalog().add_bytes(blob.as_ref().to_vec(), Source::User, &Limits::default());
        }
        names
    }

    /// [`Self::register_blob`] without the Catalog mirror: for faces read from the Catalog.
    fn register_bytes(&mut self, blob: Blob<u8>, family: Option<&str>) -> Vec<String> {
        let Some(blob) = sanitize_font_blob(blob) else {
            return Vec::new();
        };
        // The installed files of the same family come before these bytes. An override family is a
        // private alias no installed file can have, so only files already waiting under it register.
        match family {
            Some(family) => self.register_waiting(family),
            None => {
                for name in family_names(blob.as_ref()) {
                    self.prepare_family(&name);
                }
            }
        }
        let added = self.fcx.collection.register_fonts(blob, family.map(|f| FontInfoOverride { family_name: Some(f), ..Default::default() }));
        let mut names = Vec::new();
        for (id, _) in added {
            if let Some(n) = self.fcx.collection.family_name(id)
                && !names.iter().any(|x: &String| x == n)
            {
                names.push(n.to_string());
            }
        }
        // Deterministic order, user-facing families first: a collection's registration order isn't
        // stable, and macOS ships private UI faces (".Hiragino Kaku Gothic Interface") whose
        // metrics differ from the public family's.
        names.sort_by_key(|n| (is_hidden_family(n), n.to_lowercase()));
        self.ps_cache.clear();
        self.face_cache.clear();
        self.draws_cache.clear();
        self.traits_cache.clear();
        self.refresh_generics();
        self.fonts_changed();
        names
    }

    /// Marks this as the shared engine's database ([`crate::shared`]) and moves
    /// [`shared_generation`], since its fonts replace whatever caches saw before.
    pub(crate) fn mark_shared(&mut self) {
        self.shared = true;
        SHARED_GENERATION.fetch_add(1, Ordering::Relaxed);
    }

    fn refresh_generics(&mut self) {
        // Registration can change both the candidate list and which face an existing name draws.
        self.match_cache = None;
        let c = &mut self.fcx.collection;
        if let Some(inter) = c.family_id(DEFAULT_FAMILY) {
            for g in [GenericFamily::SansSerif, GenericFamily::Serif, GenericFamily::SystemUi, GenericFamily::UiSansSerif] {
                if c.generic_families(g).next().is_none() {
                    c.set_generic_families(g, std::iter::once(inter));
                }
            }
        }
        if let Some(mono) = c.family_id(MONO_FAMILY) {
            for g in [GenericFamily::Monospace, GenericFamily::UiMonospace] {
                if c.generic_families(g).next().is_none() {
                    c.set_generic_families(g, std::iter::once(mono));
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let waiting = &self.waiting;
        let mut known = |family: &str| {
            #[cfg(not(target_arch = "wasm32"))]
            if waiting.lists(family) {
                return true;
            }
            c.family_id(family).is_some()
        };
        let order = crate::cjk::ui_script_order();
        self.fallbacks = fallback_candidates(&order).into_iter().filter(|f| known(f)).map(str::to_string).collect();
        // Served fonts that are a script's fallback (the manifest's `scripts`), once they arrived.
        for f in crate::served::script_fallback_families() {
            if known(&f) && !self.fallbacks.contains(&f) {
                self.fallbacks.push(f);
            }
        }
    }

    /// Families available after the requested one (bundled default + installed coverage fonts).
    /// With missing glyph protection off (Preferences ▸ Type), only the default family shapes.
    pub(crate) fn fallback_stack(&self) -> impl Iterator<Item = &str> {
        let fallbacks = self.missing_glyph_protection.then_some(self.fallbacks.iter().map(String::as_str));
        std::iter::once(DEFAULT_FAMILY).chain(fallbacks.into_iter().flatten())
    }

    /// Preferences ▸ Type ▸ Missing Glyph Protection, applied by the engine's `apply_prefs`.
    pub fn set_missing_glyph_protection(&mut self, on: bool) {
        if self.missing_glyph_protection != on {
            self.match_cache = None;
            self.missing_glyph_protection = on;
        }
    }

    /// Is missing glyph protection on?
    pub fn missing_glyph_protection(&self) -> bool {
        self.missing_glyph_protection
    }

    /// The installed fallback family for a typed grapheme missing from the selected face.
    /// A face that is unavailable may still be loading, so do not persist a substitute for it.
    pub fn typing_fallback(&mut self, style: &photocraft_doc::text::CharStyle, grapheme: &str) -> Option<String> {
        if !self.missing_glyph_protection || grapheme.is_empty() || grapheme.chars().any(char::is_control) {
            return None;
        }
        let mut selected = style.clone();
        if selected.font_family.is_empty() {
            selected.font_family = DEFAULT_FAMILY.to_owned();
        }
        self.select_named_face(&mut selected);
        if self.face_covers(&selected.font_family, selected.weight, selected.italic, selected.caps, grapheme)? {
            return None;
        }
        self.ask_font_service();
        let families: Vec<_> = self.fallback_stack().map(str::to_owned).collect();
        families.into_iter().find(|family| self.face_covers(family, style.weight, style.italic, style.caps, grapheme) == Some(true))
    }

    /// Check the face that CSS weight and slant select, rather than guessing from the family name.
    fn face_covers(&mut self, family: &str, weight: u16, italic: bool, caps: Caps, grapheme: &str) -> Option<bool> {
        let family = self.family_info(family)?;
        let slant = if italic { FontStyle::Italic } else { FontStyle::Normal };
        let face = family.match_font(FontWidth::default(), slant, FontWeight::new(weight.clamp(1, 1000) as f32), true)?;
        let data = face.load(Some(&mut self.fcx.source_cache))?;
        let font = skrifa::FontRef::from_index(data.as_ref(), face.index()).ok()?;
        let uppercase = caps == Caps::AllCaps || (caps == Caps::SmallCaps && !Self::has_gsub_feature(&font, Tag::new(b"smcp")));
        let cmap = font.charmap();
        Some(covers_grapheme(grapheme, uppercase, |ch| cmap.map(ch).is_some_and(|id| id.to_u32() != 0), |ch, selector| cmap.map_variant(ch, selector)))
    }

    /// Like [`Self::face_covers`], but skips invisible joiners (`U+200C`, `U+200D`, `U+2060`)
    /// so missing-glyph diagnostics do not flag covered clusters that contain unmapped joiners.
    fn face_covers_diagnostic(&mut self, family: &str, weight: u16, italic: bool, caps: Caps, grapheme: &str) -> Option<bool> {
        let family = self.family_info(family)?;
        let slant = if italic { FontStyle::Italic } else { FontStyle::Normal };
        let face = family.match_font(FontWidth::default(), slant, FontWeight::new(weight.clamp(1, 1000) as f32), true)?;
        let data = face.load(Some(&mut self.fcx.source_cache))?;
        let font = skrifa::FontRef::from_index(data.as_ref(), face.index()).ok()?;
        let uppercase = caps == Caps::AllCaps || (caps == Caps::SmallCaps && !Self::has_gsub_feature(&font, Tag::new(b"smcp")));
        let cmap = font.charmap();
        Some(covers_grapheme_inner(
            grapheme,
            uppercase,
            true,
            |ch| cmap.map(ch).is_some_and(|id| id.to_u32() != 0),
            |ch, selector| cmap.map_variant(ch, selector),
        ))
    }

    /// If `family`'s matched face for `(weight, italic)` covers `grapheme` (skipping invisible
    /// joiners), returns `(family_name, postscript_name)`.
    fn face_coverage_face(&mut self, family: &str, weight: u16, italic: bool, caps: Caps, grapheme: &str) -> Option<(String, Option<String>)> {
        let info = self.family_info(family)?;
        let family_name = info.name().to_owned();
        let slant = if italic { FontStyle::Italic } else { FontStyle::Normal };
        let face = info.match_font(FontWidth::default(), slant, FontWeight::new(weight.clamp(1, 1000) as f32), true)?;
        let data = face.load(Some(&mut self.fcx.source_cache))?;
        let font = skrifa::FontRef::from_index(data.as_ref(), face.index()).ok()?;
        let uppercase = caps == Caps::AllCaps || (caps == Caps::SmallCaps && !Self::has_gsub_feature(&font, Tag::new(b"smcp")));
        let cmap = font.charmap();
        if !covers_grapheme_inner(
            grapheme,
            uppercase,
            true,
            |ch| cmap.map(ch).is_some_and(|id| id.to_u32() != 0),
            |ch, selector| cmap.map_variant(ch, selector),
        ) {
            return None;
        }
        let postscript_name = font.localized_strings(StringId::POSTSCRIPT_NAME).english_or_first().map(|s| s.to_string()).filter(|s| !s.is_empty());
        Some((family_name, postscript_name))
    }

    /// Contiguous byte ranges of `layer` whose requested run font lacks a glyph,
    /// together with the fallback face that renders each range (or `None` when no fallback
    /// covers it and it draws as `.notdef`).
    ///
    /// Control characters (such as `\n`, `\r`, `\t`) are skipped, matching [`Self::typing_fallback`].
    pub fn missing_glyph_runs(&mut self, layer: &TextLayer) -> Vec<MissingGlyphRun> {
        use std::borrow::Cow;

        if layer.text.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<MissingGlyphRun> = Vec::new();
        let mut base_fallback_families: Option<Vec<String>> = None;
        let mut digit_ctx = crate::digits::Context::default();
        let mut at = 0usize;
        for run in layer.char_runs() {
            let end = at.saturating_add(run.len).min(layer.text.len());
            let Some(slice) = layer.text.get(at..end) else {
                at = end;
                continue;
            };
            if slice.is_empty() {
                at = end;
                continue;
            }
            let requested_font = if run.style.font_family.is_empty() { DEFAULT_FAMILY.to_owned() } else { run.style.font_family.clone() };
            let mut selected = run.style.clone();
            crate::layout::adopt_postscript_face(self, &mut selected);
            if selected.font_family.is_empty() {
                selected.font_family = DEFAULT_FAMILY.to_owned();
            }
            self.select_named_face(&mut selected);
            let serif_run = crate::craft_fonts::is_serif_family(&selected.font_family);
            let mut run_fallback_families: Option<Vec<String>> = None;

            type FallbackFace = (Option<String>, Option<String>);
            let mut by_grapheme: HashMap<String, Option<FallbackFace>> = HashMap::new();
            for (rel_start, rel_end) in grapheme_spans(slice) {
                let Some(grapheme) = slice.get(rel_start..rel_end) else {
                    continue;
                };
                // Apply the same digit transformation and per-paragraph context as layout shaping,
                // while keeping `at + rel_start..at + rel_end` in the original layer text.
                let mut transformed: Option<String> = None;
                for (ci, ch) in grapheme.char_indices() {
                    if matches!(ch, '\r' | '\n') {
                        digit_ctx = crate::digits::Context::default();
                        if let Some(buf) = &mut transformed {
                            buf.push(ch);
                        }
                        continue;
                    }
                    let drawn = crate::digits::styled(ch, selected.digits, digit_ctx);
                    digit_ctx.see(ch);
                    if drawn != ch {
                        let buf = transformed.get_or_insert_with(|| grapheme[..ci].to_owned());
                        buf.push(drawn);
                    } else if let Some(buf) = &mut transformed {
                        buf.push(ch);
                    }
                }
                let rendered: Cow<'_, str> = match transformed {
                    Some(buf) => Cow::Owned(buf),
                    None => Cow::Borrowed(grapheme),
                };
                let missing = if let Some(cached) = by_grapheme.get(rendered.as_ref()) {
                    cached.clone()
                } else {
                    let computed = if rendered.is_empty()
                        || rendered.chars().any(char::is_control)
                        || self.face_covers_diagnostic(&selected.font_family, selected.weight, selected.italic, selected.caps, rendered.as_ref()) == Some(true)
                    {
                        None
                    } else {
                        if base_fallback_families.is_none() {
                            self.register_fallbacks_for(&layer.text);
                            if rendered.as_ref() != grapheme {
                                self.register_fallbacks_for(rendered.as_ref());
                            }
                            base_fallback_families = Some(self.fallback_stack().map(str::to_owned).collect());
                        }
                        let find_in_stack = |db: &mut Self, families: &[String]| {
                            families.iter().find_map(|family| db.face_coverage_face(family, selected.weight, selected.italic, selected.caps, rendered.as_ref()))
                        };
                        let resolve_for_run = |db: &mut Self, base: &[String], run_cache: &mut Option<Vec<String>>| {
                            if serif_run {
                                let ordered = run_cache.get_or_insert_with(|| crate::craft_fonts::mincho_first(base));
                                find_in_stack(db, ordered)
                            } else {
                                find_in_stack(db, base)
                            }
                        };
                        let mut resolved = resolve_for_run(self, base_fallback_families.as_deref().unwrap_or(&[]), &mut run_fallback_families);
                        if resolved.is_none() && rendered.as_ref() != grapheme {
                            self.register_fallbacks_for(rendered.as_ref());
                            base_fallback_families = Some(self.fallback_stack().map(str::to_owned).collect());
                            run_fallback_families = None;
                            resolved = resolve_for_run(self, base_fallback_families.as_deref().unwrap_or(&[]), &mut run_fallback_families);
                        }
                        Some(resolved.map_or((None, None), |(family, ps)| (Some(family), ps)))
                    };
                    by_grapheme.insert(rendered.into_owned(), computed.clone());
                    computed
                };
                if let Some((fallback_family, fallback_postscript_name)) = missing {
                    let abs_start = at + rel_start;
                    let abs_end = at + rel_end;
                    if let Some(last) = out.last_mut().filter(|last| {
                        last.range.end == abs_start
                            && last.requested_font == requested_font
                            && last.fallback_family == fallback_family
                            && last.fallback_postscript_name == fallback_postscript_name
                    }) {
                        last.range.end = abs_end;
                    } else {
                        out.push(MissingGlyphRun {
                            range: abs_start..abs_end,
                            requested_font: requested_font.clone(),
                            fallback_family,
                            fallback_postscript_name,
                        });
                    }
                }
            }
            at = end;
        }
        out
    }

    /// All family names, sorted.
    pub fn families(&mut self) -> Vec<String> {
        self.ask_font_service();
        // The collection lists only what it could load: a file it rejects (a font without a
        // character map, an empty suitcase font) must not be listed by its catalog name.
        self.register_all_waiting();
        // Private system faces (a leading '.', e.g. macOS ".SF NS") are hidden, as in Photoshop.
        let mut v: Vec<String> = self.fcx.collection.family_names().map(str::to_string).collect();
        v.retain(|n| !is_hidden_family(n));
        v.sort_by_key(|s| s.to_lowercase());
        v.dedup();
        v
    }

    /// Each listed family's localized (non-English) name, for font menus with Preferences ▸ Type ▸
    /// Show Font Names in English off (Photoshop then lists e.g. "MS Gothic" as "ＭＳ ゴシック").
    /// Families without one are absent. Read from the same name ID the family name comes from
    /// (typographic family, else family), so the pair always names the same family. Documents keep
    /// the English family: this is a display label only.
    pub fn localized_family_names(&mut self) -> HashMap<String, String> {
        let mut out = HashMap::new();
        for family in self.families() {
            let Some(info) = self.family_info(&family) else {
                continue;
            };
            let Some(face) = info.fonts().first() else {
                continue;
            };
            let Some(blob) = face.load(Some(&mut self.fcx.source_cache)) else {
                continue;
            };
            let Ok(font) = skrifa::FontRef::from_index(blob.as_ref(), face.index()) else {
                continue;
            };
            let names =
                |id| -> Vec<(String, Option<String>)> { font.localized_strings(id).map(|s| (s.chars().collect(), s.language().map(str::to_string))).collect() };
            let typographic = names(StringId::TYPOGRAPHIC_FAMILY_NAME);
            let names = if typographic.is_empty() { names(StringId::FAMILY_NAME) } else { typographic };
            if let Some(local) = localized_name(&family, &names) {
                out.insert(family, local);
            }
        }
        out
    }

    pub fn has_family(&mut self, name: &str) -> bool {
        self.prepare_family(name);
        self.fcx.collection.family_id(name).is_some()
    }

    /// Whether the face selected for a character style exposes an OpenType GSUB feature.
    ///
    /// This deliberately checks the matched face, rather than every face in the family: a
    /// regular face can lack a feature that its italic or bold sibling has (or vice versa).
    pub(crate) fn selected_face_has_feature(&mut self, family: &str, weight: u16, italic: bool, feature: Tag) -> bool {
        let family = if family.is_empty() || !self.has_family(family) { DEFAULT_FAMILY } else { family };
        let Some((blob, index)) = self.matched_face(family, weight, italic) else {
            return false;
        };
        let Ok(font) = skrifa::FontRef::from_index(blob.as_ref(), index) else {
            return false;
        };
        Self::has_gsub_feature(&font, feature)
    }

    /// The data and collection index of the face of `family` that CSS weight and slant select.
    fn matched_face(&mut self, family: &str, weight: u16, italic: bool) -> Option<(Blob<u8>, u32)> {
        // The bundled default family is complete: a weight or slant it lacks draws the nearest face.
        if family != DEFAULT_FAMILY && !self.known_faces(family).iter().any(|f| f.spans(weight, italic)) {
            self.ask_font_service();
        }
        let info = self.family_info(family)?;
        let style = if italic { FontStyle::Italic } else { FontStyle::Normal };
        let font = info.match_font(FontWidth::default(), style, FontWeight::new(weight.clamp(1, 1000) as f32), true)?;
        let blob = font.load(Some(&mut self.fcx.source_cache))?;
        Some((blob, font.index()))
    }

    /// The OpenType features the face of the character run at character `ci` of `layer` offers to that character:
    /// the face's features for the script of the text at `ci` and the run's language, falling back to the script's
    /// default language system, or every feature the face lists for a run with no language (#18314). Past the end it
    /// reads the last run and the script of the text before the end. The face is the one layout draws the run with,
    /// PostScript names included. `None` when the run's family is not available (a missing font), its face can't be
    /// read, or the face does not draw the character that decides the script (a fallback face does, which is not
    /// read): what the face offers is unknown then.
    pub fn opentype_features_at(&mut self, layer: &photocraft_doc::TextLayer, ci: usize) -> Option<crate::opentype_features::AvailableFeatures> {
        self.opentype_features_over(layer, Some([ci, ci]))
    }

    /// What a command that formats the characters `range` (character indices; `None`: the whole layer) of `layer`
    /// can apply: the features each run in it offers ([`Self::opentype_features_at`]), merged, for the scripts of
    /// the text in it too: one style run can hold text of several scripts, which the shaper sets through different
    /// script tables, and a layer holds runs of different languages. A range with no characters reads the run at its
    /// position. `None` when what any of them offers is unknown (see `opentype_features_at`).
    pub fn opentype_features_over(
        &mut self,
        layer: &photocraft_doc::TextLayer,
        range: Option<[usize; 2]>,
    ) -> Option<crate::opentype_features::AvailableFeatures> {
        let text = &layer.text;
        let mut merged: Option<crate::opentype_features::AvailableFeatures> = None;
        for (style, lo, hi) in crate::opentype_features::covered_runs(layer, range) {
            let (blob, index) = self.drawn_face(&style)?;
            let font = skrifa::FontRef::from_index(blob.as_ref(), index).ok()?;
            // The script comes from the text around each position, not from the run's first letter.
            let mut positions = vec![lo];
            positions.extend(crate::opentype_features::script_starts(text, lo, hi).into_iter().filter(|at| *at != lo));
            for at in positions {
                let found = crate::opentype_features::features_if_covered(&font, text, at, style.language.as_deref())?;
                match &mut merged {
                    Some(all) => all.merge(&found),
                    None => merged = Some(found),
                }
            }
        }
        merged
    }

    /// The data and collection index of the face layout draws a run of `style` with: the family that holds its
    /// PostScript face first, then the face the style names (#18314). `None` for a family that is not installed.
    fn drawn_face(&mut self, style: &photocraft_doc::text::CharStyle) -> Option<(Blob<u8>, u32)> {
        let mut style = style.clone();
        crate::layout::adopt_postscript_face(self, &mut style);
        if style.font_family.is_empty() {
            style.font_family = DEFAULT_FAMILY.to_owned();
        }
        if !self.has_family(&style.font_family) {
            return None;
        }
        self.select_named_face(&mut style);
        self.matched_face(&style.font_family, style.weight, style.italic)
    }

    /// Whether the face a character style selects has the OpenType GSUB feature `tag` (four ASCII
    /// characters, e.g. `"expt"`); `false` for any other tag.
    pub fn style_has_feature(&mut self, style: &photocraft_doc::text::CharStyle, tag: &str) -> bool {
        let Ok(bytes) = <[u8; 4]>::try_from(tag.as_bytes()) else {
            return false;
        };
        if !tag.is_ascii() {
            return false;
        }
        let tag = Tag::new(&bytes);
        // The face layout draws the run with, which CSS weight and slant alone may not name (#27104).
        match self.drawn_face(style) {
            Some((blob, index)) => skrifa::FontRef::from_index(blob.as_ref(), index).is_ok_and(|font| Self::has_gsub_feature(&font, tag)),
            // A family that is not installed: the default family stands in.
            None => self.selected_face_has_feature(&style.font_family, style.weight, style.italic, tag),
        }
    }

    fn has_gsub_feature(font: &skrifa::FontRef<'_>, feature: Tag) -> bool {
        font.gsub()
            .ok()
            .and_then(|gsub| gsub.feature_list().ok())
            .is_some_and(|features| features.feature_records().iter().any(|record| record.feature_tag() == feature))
    }

    /// Faces of a family, preserving names even when multiple faces share CSS attributes.
    pub fn faces(&mut self, family: &str) -> Vec<FaceInfo> {
        self.ask_font_service();
        self.known_faces(family)
    }

    /// [`Self::faces`] without asking the font service for more faces of a family the font folders
    /// have. For a caller that looks for one face and asks when it is not among these.
    pub(crate) fn known_faces(&mut self, family: &str) -> Vec<FaceInfo> {
        if let Some(faces) = self.face_cache.get(family) {
            return faces.clone();
        }
        let Some(info) = self.family_info(family) else {
            return Vec::new();
        };
        let faces: Vec<_> = info
            .fonts()
            .iter()
            .map(|f| {
                let blob = f.load(Some(&mut self.fcx.source_cache));
                let font = blob.as_ref().and_then(|b| skrifa::FontRef::from_index(b.as_ref(), f.index()).ok());
                let name = |id| font.as_ref().and_then(|f| f.localized_strings(id).english_or_first()).map(|s| s.to_string()).filter(|s| !s.is_empty());
                let italic = !matches!(f.style(), FontStyle::Normal);
                FaceInfo {
                    family: info.name().to_string(),
                    style: name(StringId::TYPOGRAPHIC_SUBFAMILY_NAME)
                        .or_else(|| name(StringId::SUBFAMILY_NAME))
                        .unwrap_or_else(|| fallback_style(f.weight().value(), italic)),
                    postscript_name: name(StringId::POSTSCRIPT_NAME),
                    weight: f.weight().value(),
                    italic,
                    axes: f.axes().iter().map(|a| (a.tag.to_string(), a.min, a.default, a.max)).collect(),
                    font_axes: blob.as_ref().map_or_else(Vec::new, |b| read_axes(b.as_ref(), f.index())),
                    instances: blob.as_ref().map_or_else(Vec::new, |b| read_named_instances(b.as_ref(), f.index())),
                    instance_postscript_names: font.as_ref().map_or_else(Vec::new, instance_postscript_names),
                }
            })
            .collect();
        self.face_cache.insert(family.to_string(), faces.clone());
        faces
    }

    /// What the font menu filters and sorts a family by ([`crate::font_class`]), read from its
    /// regular face (the upright face nearest weight 400). `None` when the family is unknown or
    /// none of its fonts can be read.
    pub fn family_traits(&mut self, family: &str) -> Option<crate::FamilyTraits> {
        if let Some(t) = self.traits_cache.get(family) {
            return t.clone();
        }
        let traits = (|| {
            let info = self.family_info(family)?;
            let face = info.fonts().iter().min_by_key(|f| (!matches!(f.style(), FontStyle::Normal), (f.weight().value() - 400.0).abs() as u32))?.clone();
            let blob = face.load(Some(&mut self.fcx.source_cache))?;
            let font = skrifa::FontRef::from_index(blob.as_ref(), face.index()).ok()?;
            Some(crate::font_class::traits_of(family, &font))
        })();
        self.traits_cache.insert(family.to_string(), traits.clone());
        traits
    }

    /// The PostScript name for an exact weight and slant. A matching explicit style takes precedence even if
    /// that face has no PostScript name. Otherwise prefer Regular when styles share the requested attributes.
    pub fn postscript_at_weight(&mut self, family: &str, weight: u16, italic: bool, requested_style: Option<&str>) -> Option<String> {
        self.face_at_weight(family, weight, italic, requested_style).and_then(|face| face.postscript_name)
    }

    /// The installed face at an exact weight and slant, preferring the requested style, then Regular.
    pub fn face_at_weight(&mut self, family: &str, weight: u16, italic: bool, requested_style: Option<&str>) -> Option<FaceInfo> {
        let named = |face: &FaceInfo| requested_style.is_none_or(|name| face.style.eq_ignore_ascii_case(name));
        let pick = |faces: Vec<FaceInfo>| {
            faces
                .into_iter()
                .filter(|face| face.italic == italic && face.weight.round() as u16 == weight)
                .min_by_key(|face| (!named(face), !face.style.eq_ignore_ascii_case("Regular")))
        };
        let face = pick(self.known_faces(family));
        if face.as_ref().is_some_and(named) || !self.ask_font_service() { face } else { pick(self.known_faces(family)) }
    }

    /// Resolve a menu style to its actual metadata instead of guessing from its spelling.
    pub fn named_face(&mut self, family: &str, style: &str) -> Option<FaceInfo> {
        let find = |faces: Vec<FaceInfo>| faces.into_iter().find(|f| f.style.eq_ignore_ascii_case(style));
        let face = find(self.known_faces(family));
        if face.is_some() || !self.ask_font_service() { face } else { find(self.known_faces(family)) }
    }

    /// Whether `family` has a face that draws a style naming the PostScript face `ps` at `weight`
    /// and `italic` as stored: the face of that name, a variable face's named instance of that
    /// name, or a face of that weight and slant (a variable face whose weight axis spans it
    /// counts). A family with only other faces draws such text in a different face (#10142).
    pub fn family_draws_face(&mut self, family: &str, ps: &str, weight: u16, italic: bool) -> bool {
        let key = (family.to_string(), ps.to_string(), weight, italic);
        if let Some(&draws) = self.draws_cache.get(&key) {
            return draws;
        }
        let mut draws = self.family_draws_face_uncached(family, ps, weight, italic);
        if !draws && self.ask_font_service() {
            draws = self.family_draws_face_uncached(family, ps, weight, italic);
        }
        self.draws_cache.insert(key, draws);
        draws
    }

    fn family_draws_face_uncached(&mut self, family: &str, ps: &str, weight: u16, italic: bool) -> bool {
        let faces = self.known_faces(family);
        if faces.iter().any(|f| f.postscript_name.as_deref() == Some(ps)) {
            return true;
        }
        if faces.iter().any(|f| f.spans(weight, italic)) {
            return true;
        }
        // The lookup rendering uses for a variable face's named instance.
        self.named_instance(family, &faces, ps, NameMatch::LooseBySubfamily).is_some()
    }

    /// Select an exact face for shaping. Private aliases are runtime-only: the document keeps
    /// its public family and PostScript name. CSS matching alone cannot distinguish e.g. the
    /// numeric subfamilies of Yoon fonts, all of which declare weight 400 / normal.
    ///
    /// A PostScript name that no face has may name an instance of a variable face
    /// ("Bahnschrift-LightCondensed"): that face is selected and the instance's axis values are
    /// added to the style's variations, keeping any axis the style sets itself (#8797). Faces are
    /// tried in this order: exact PostScript name, named instance, then style, weight and italic.
    /// A static face found that way gives way to a variable face of the family when it is not at
    /// the asked weight, or lacks a width the style sets ([`Self::weight_axis_face`], #27104).
    pub(crate) fn select_named_face(&mut self, style: &mut photocraft_doc::text::CharStyle) {
        let family = style.font_family.clone();
        // No family is the default one, drawn as it is: nothing to select or to ask for.
        if family.is_empty() {
            return;
        }
        let mut faces = self.known_faces(&family);
        // The bundled default family is complete: a weight or slant it lacks (Inter has no bold or
        // italic) draws the nearest face, so only a PostScript name it lacks asks.
        let complete = family == DEFAULT_FAMILY && style.postscript_name.is_none();
        if !complete && !holds_face(&faces, style) && self.ask_font_service() {
            faces = self.known_faces(&family);
        }
        let index = style.postscript_name.as_ref().and_then(|ps| faces.iter().position(|f| f.postscript_name.as_ref() == Some(ps)));
        // The named instance is tried before the style-and-weight fallback: a variable face's own
        // style ("Regular") can match a populated `font_style` and would drop the instance's axes.
        let instance = match (index, &style.postscript_name) {
            (None, Some(ps)) => self.named_instance(&family, &faces, ps, NameMatch::LooseBySubfamily),
            _ => None,
        };
        if let Some((_, axes)) = &instance {
            for (axis, value) in axes {
                if !style.variations.iter().any(|v| &v.axis == axis) {
                    style.variations.push(photocraft_doc::text::FontVariation { axis: axis.clone(), value: *value });
                }
            }
        }
        let index = index.or(instance.map(|(i, _)| i)).or_else(|| {
            faces.iter().position(|f| {
                !style.font_style.is_empty()
                    && f.style.eq_ignore_ascii_case(&style.font_style)
                    && f.weight.round() as u16 == style.weight
                    && f.italic == style.italic
            })
        });
        let face = index.and_then(|i| faces.get(i));
        let italic = face.map_or(style.italic, |f| f.italic);
        let variable = self.weight_axis_face(&family, style, italic, index);
        // Shaping asks an upright face with a slant axis for +14, a backward slant that a
        // forward-only axis clamps to upright: give it the axis' own forward slant.
        if italic
            && !style.variations.iter().any(|v| v.axis == "slnt")
            && let Some(drawn) = variable.or_else(|| if index.is_none() { self.css_match(&family, style.weight, italic) } else { None })
            && let Some(face) = faces.get(drawn).filter(|f| !f.italic && !f.axes.iter().any(|(tag, ..)| tag == "ital"))
            && let Some((_, min, ..)) = face.axes.iter().find(|(tag, min, ..)| tag == "slnt" && *min < 0.0)
        {
            style.variations.push(photocraft_doc::text::FontVariation { axis: "slnt".into(), value: min.max(-14.0) });
        }
        // Shaping reads serif or sans from the family name, which an alias hides. A style that
        // named no face kept that name before the variable face took over (#27104).
        let serif = index.is_none() && crate::craft_fonts::is_serif_family(&family);
        if let Some(variable) = variable
            && let Some(alias) = self.face_alias(&family, variable, serif)
        {
            if let Some(index) = index
                && !style.variations.iter().any(|v| v.axis == "wdth")
                && let Some(width) = self.width_to_keep(&family, index)
            {
                style.variations.push(photocraft_doc::text::FontVariation { axis: "wdth".into(), value: width });
            }
            // The weight and slant stay as asked: shaping sets the face's axes from them.
            style.font_family = alias;
            style.italic = italic;
            return;
        }
        let (Some(index), Some(face)) = (index, face) else { return };
        let Some(alias) = self.face_alias(&family, index, false) else { return };
        style.font_family = alias;
        style.weight = face.weight.round() as u16;
        style.italic = italic;
    }

    /// The private family name under which face `index` of `family` is registered alone. With
    /// `serif`, a name that [`crate::craft_fonts::is_serif_family`] reads as serif.
    fn face_alias(&mut self, family: &str, index: usize, serif: bool) -> Option<String> {
        let key = (family.to_string(), index, serif);
        if let Some(alias) = self.face_aliases.get(&key) {
            return Some(alias.clone());
        }
        let info = self.family_info(family)?;
        let font = info.fonts().get(index)?;
        let blob = isolated_face(font.load(Some(&mut self.fcx.source_cache))?, font.index())?;
        let class = if serif { "-serif" } else { "" };
        let alias = format!(".PhotoCraft-face-{}-{index}{class}", info.id().to_u64());
        self.fcx.collection.register_fonts(blob, Some(FontInfoOverride { family_name: Some(&alias), ..Default::default() }));
        self.face_aliases.insert(key, alias.clone());
        Some(alias)
    }

    /// The face of `family` (index into its faces) that CSS matching picks for a weight and slant.
    fn css_match(&mut self, family: &str, weight: u16, italic: bool) -> Option<usize> {
        let slant = if italic { FontStyle::Italic } else { FontStyle::Normal };
        self.family_info(family)?.match_index(FontWidth::default(), slant, FontWeight::new(f32::from(weight.clamp(1, 1000))), true)
    }

    /// The variable face of `family` that draws `style` when the face chosen for it cannot: `named`,
    /// the face the style names, or without one the face CSS matching picks. CSS matching compares
    /// nominal weights only, so beside static faces a variable face counts as its default weight and
    /// loses to the static face nearest the asked one (#27104). The asked weight is the style's
    /// `wght` axis value, else (for no named face) its weight. A
    /// chosen face at that weight also gives way when the style, naming no face, sets a `wdth` value
    /// that only the variable face reaches. The replacement draws the `wdth` and `slnt` values the
    /// chosen face draws, a named instance's included. `None` keeps the chosen face: it draws both,
    /// or no variable face of `italic`'s slant and that width and slant does better.
    fn weight_axis_face(&mut self, family: &str, style: &photocraft_doc::text::CharStyle, italic: bool, named: Option<usize>) -> Option<usize> {
        let axis_value = |tag: &str| style.variations.iter().find(|v| v.axis == tag).map(|v| v.value);
        let weight = match (axis_value("wght"), named) {
            (Some(w), _) => w,
            (None, None) => f32::from(style.weight),
            (None, Some(_)) => return None,
        };
        let chosen = named.or_else(|| self.css_match(family, style.weight, italic))?;
        let info = self.family_info(family)?;
        let fonts = info.fonts();
        let chosen = fonts.get(chosen)?;
        let reaches = |f: &FontInfo, tag: &str, value: f32| f.axes().iter().any(|a| a.tag == tag && (a.min..=a.max).contains(&value));
        // A static face the style names has its own width; a width left on the style does not
        // replace it. A variable face with a width axis is drawn at the style's value.
        let width = axis_value("wdth").filter(|_| named.is_none() || chosen.axes().iter().any(|a| a.tag == "wdth"));
        // The slant the chosen face draws through its axis.
        let slant = axis_value("slnt").filter(|v| *v != 0.0 && reaches(chosen, "slnt", *v));
        let at_width = |f: &FontInfo| width.is_none_or(|w| reaches(f, "wdth", w) || (f.width().percentage() - w).abs() < 0.5);
        let at_weight = reaches(chosen, "wght", weight) || (chosen.weight().value() - weight).abs() < 0.01;
        if at_weight && at_width(chosen) {
            return None;
        }
        let slanted = |f: &FontInfo| !matches!(f.style(), FontStyle::Normal);
        let slant_fits = |f: &FontInfo| slanted(f) == italic || (italic && (f.has_italic_axis() || f.has_slant_axis()));
        let (index, face) = fonts
            .iter()
            .enumerate()
            .filter(|(_, f)| reaches(f, "wght", weight))
            .filter(|(_, f)| slant_fits(f) || !slant_fits(chosen))
            .filter(|(_, f)| slant.is_none_or(|s| reaches(f, "slnt", s) || (italic && slanted(f))))
            .filter(|(_, f)| (width.is_some() && at_width(f)) || f.width() == chosen.width() || reaches(f, "wdth", chosen.width().percentage()))
            // A width the chosen face draws is not given up for the weight.
            .filter(|(_, f)| at_width(f) || !at_width(chosen))
            .min_by_key(|(_, f)| (!at_width(f), slanted(f) != italic))?;
        // A chosen face at the asked weight is only left for one that adds the asked width.
        (!at_weight || at_width(face)).then_some(index)
    }

    /// Whether only a variable face of the style's family has the weight and width `style` asks for,
    /// not the static face that matches it best. The style's PostScript name is not looked at.
    pub fn needs_variable_face(&mut self, style: &photocraft_doc::text::CharStyle) -> bool {
        self.weight_axis_face(&style.font_family, style, style.italic, None).is_some()
    }

    /// The width, in percent, of face `index` of `family` when it is not the normal width and a
    /// variable face of the family can be set to it.
    fn width_to_keep(&mut self, family: &str, index: usize) -> Option<f32> {
        let info = self.family_info(family)?;
        let width = info.fonts().get(index)?.width();
        (width != FontWidth::default() && self.reaches_width(family, width.percentage())).then(|| width.percentage())
    }

    fn reaches_width(&mut self, family: &str, width: f32) -> bool {
        self.faces(family).iter().any(|f| f.axes.iter().any(|(tag, min, _, max)| tag == "wdth" && (*min..=*max).contains(&width)))
    }

    /// The `wdth` and `slnt` axis values that keep the width and slant of the face or named instance
    /// `ps` of `family` once the style no longer names it (its weight changed). Empty for a static
    /// face of normal width, a name the family lacks, or a family with no variable face of that width.
    pub fn named_shape_axes(&mut self, family: &str, ps: &str) -> Vec<(String, f32)> {
        let faces = self.faces(family);
        if let Some(index) = faces.iter().position(|f| f.postscript_name.as_deref() == Some(ps)) {
            return self.width_to_keep(family, index).map(|width| ("wdth".to_string(), width)).into_iter().collect();
        }
        let axes = self.named_instance(family, &faces, ps, NameMatch::LooseBySubfamily).map(|(_, axes)| axes).unwrap_or_default();
        axes.into_iter().filter(|(tag, value)| tag == "wdth" || (tag == "slnt" && *value != 0.0)).collect()
    }

    /// The named instance `style` of a variable face of `family`, for a style name no face has
    /// ("Bold" beside static faces up to SemiBold), preferring the slant `italic`.
    pub fn named_style_instance(&mut self, family: &str, style: &str, italic: bool) -> Option<StyleInstance> {
        // An instance whose name is missing reads as an empty one.
        if style.trim().is_empty() {
            return None;
        }
        let mut found: Vec<StyleInstance> = Vec::new();
        for face in self.faces(family) {
            for instance in &face.instances {
                if !instance.name.eq_ignore_ascii_case(style) {
                    continue;
                }
                let axis = |tag: &[u8; 4]| instance.coordinates.iter().find(|(t, _)| t == tag).map(|(_, v)| *v);
                found.push(StyleInstance {
                    weight: axis(b"wght").unwrap_or(face.weight).clamp(1.0, 1000.0).round() as u16,
                    italic: face.italic || axis(b"ital").is_some_and(|v| v >= 0.5) || axis(b"slnt").is_some_and(|v| v != 0.0),
                    width: axis(b"wdth"),
                    slant: axis(b"slnt").filter(|v| *v != 0.0),
                });
            }
        }
        found.into_iter().min_by_key(|i| i.italic != italic)
    }

    /// The variable face of `family` (index into `faces`) with a named instance whose PostScript
    /// name is `ps`, and that instance's axis values. An instance without a PostScript name of its
    /// own is named as Adobe Technical Note #5902 derives it: the variations prefix (name 25, else
    /// the family name) and the subfamily name without spaces, joined by a hyphen. Names compare
    /// without punctuation or case, or, with [`NameMatch::Literal`], keeping the hyphen. With
    /// [`NameMatch::LooseBySubfamily`], the subfamily alone also matches the part of `ps` after
    /// the first hyphen, since the prefix a document stored can differ from the font's; that
    /// holds only once the family is known, not in a search of every family.
    fn named_instance(&mut self, family: &str, faces: &[FaceInfo], ps: &str, mode: NameMatch) -> Option<(usize, Vec<(String, f32)>)> {
        let literal = mode == NameMatch::Literal;
        let by_subfamily = mode == NameMatch::LooseBySubfamily;
        let key = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric() || (literal && *c == '-')).map(|c| c.to_ascii_lowercase()).collect::<String>();
        let wanted = key(ps);
        let wanted_style = ps.split_once('-').map(|(_, s)| key(s));
        let join = if literal { "-" } else { "" };
        let info = self.family_info(family)?;
        for (index, face) in info.fonts().iter().enumerate() {
            if faces.get(index).is_none_or(|f| f.axes.is_empty()) {
                continue;
            }
            let Some(blob) = face.load(Some(&mut self.fcx.source_cache)) else { continue };
            let Ok(font) = skrifa::FontRef::from_index(blob.as_ref(), face.index()) else { continue };
            let name = |id: StringId| font.localized_strings(id).english_or_first().map(|s| s.to_string()).filter(|s| !s.is_empty());
            let prefix = name(StringId::VARIATIONS_POSTSCRIPT_NAME_PREFIX)
                .or_else(|| name(StringId::TYPOGRAPHIC_FAMILY_NAME))
                .or_else(|| name(StringId::FAMILY_NAME))
                .unwrap_or_default();
            for instance in font.named_instances().iter() {
                let subfamily = name(instance.subfamily_name_id()).unwrap_or_default();
                let own = instance.postscript_name_id().and_then(name);
                let matches = match own {
                    Some(own) => key(&own) == wanted,
                    None => {
                        format!("{}{join}{}", key(&prefix), key(&subfamily)) == wanted
                            || (by_subfamily && !subfamily.is_empty() && wanted_style.as_deref() == Some(key(&subfamily).as_str()))
                    }
                };
                if matches {
                    let axes = font.axes().iter().map(|a| a.tag().to_string()).zip(instance.user_coords()).collect();
                    return Some((index, axes));
                }
            }
        }
        None
    }

    /// Finds a face by PostScript name (as stored in PSD files): exact match by reading the
    /// `name` table of candidate faces, else a heuristic split (`Arial-BoldMT` → Arial, 700).
    pub fn resolve_postscript(&mut self, ps: &str) -> ResolvedFont {
        if let Some(Some(r)) = self.ps_cache.get(ps) {
            return r.clone();
        }
        let guess = guess_from_postscript(ps);
        let exact = self.find_exact(ps, &guess.family);
        let r = exact.unwrap_or_else(|| {
            // Keep the guessed family only if we have it; otherwise let fallback pick.
            let mut g = guess.clone();
            if !self.has_family(&g.family)
                && let Some(f) = self.families().into_iter().find(|f| f.replace(' ', "").eq_ignore_ascii_case(&g.family.replace(' ', "")))
            {
                g.family = f;
            }
            g
        });
        self.ps_cache.insert(ps.to_string(), Some(r.clone()));
        r
    }

    /// The installed face whose PostScript name is `ps`, else the named instance of an installed
    /// variable face that `ps` names. A PSD stores an instance's name as the font derives it,
    /// with the variations prefix (name 25) the font declares: Google Fonts' variable fonts with an
    /// italic companion give "JosefinSansRoman-Bold" for the family "Josefin Sans", which no face
    /// has and the guessed family "Josefin Sans Roman" misses (#11527, #10265).
    fn find_exact(&mut self, ps: &str, family_guess: &str) -> Option<ResolvedFont> {
        let first_word = family_guess.split(' ').next().unwrap_or(family_guess).to_lowercase();
        let mut candidates = self.families();
        candidates.sort_by_key(|f| !f.to_lowercase().replace(' ', "").starts_with(&first_word));
        for fam in &candidates {
            for face in self.faces(fam) {
                let Some(name) = face.postscript_name else { continue };
                let resolved = ResolvedFont { family: face.family, weight: face.weight.round() as u16, italic: face.italic, exact: true };
                self.ps_cache.insert(name.clone(), Some(resolved.clone()));
                if name == ps {
                    return Some(resolved);
                }
            }
        }
        // A static face named exactly wins over an instance, so instances are searched after. A
        // name that matches literally in any family wins over one that matches only once
        // punctuation is dropped, which another installed family can also satisfy.
        for mode in [NameMatch::Literal, NameMatch::Loose] {
            for fam in &candidates {
                let faces = self.faces(fam);
                if faces.iter().all(|f| f.axes.is_empty()) {
                    continue;
                }
                let Some((index, axes)) = self.named_instance(fam, &faces, ps, mode) else { continue };
                let Some(face) = faces.get(index) else { continue };
                let axis = |tag: &str| axes.iter().find(|(a, _)| a == tag).map(|(_, v)| *v);
                let weight = axis("wght").unwrap_or(face.weight).clamp(1.0, 1000.0).round() as u16;
                let italic = face.italic || axis("ital").is_some_and(|v| v >= 0.5) || axis("slnt").is_some_and(|v| v != 0.0);
                return Some(ResolvedFont { family: face.family.clone(), weight, italic, exact: true });
            }
        }
        None
    }
}

/// How [`FontDb::named_instance`] compares a PostScript name with an instance's.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NameMatch {
    /// Ignoring case but keeping the hyphen.
    Literal,
    /// Ignoring case and punctuation.
    Loose,
    /// [`NameMatch::Loose`], and the subfamily alone matches the part after the first hyphen.
    LooseBySubfamily,
}

/// Maximum faces and cumulative variation axes admitted from a single font blob.
const MAX_COLLECTION_FACES: usize = 256;
const MAX_COLLECTION_AXES: usize = 4096;

/// Validates `blob` before handing it to `fontique`, deduplicating repeated TTC table-directory
/// offsets and rejecting collections with excessive faces or variation axes.
fn sanitize_font_blob(blob: Blob<u8>) -> Option<Blob<u8>> {
    let data = blob.as_ref();
    if data.len() > 256 * 1024 * 1024 {
        return None;
    }
    match FileRef::new(data).ok()? {
        FileRef::Font(font) => {
            if font.axes().len() > MAX_COLLECTION_AXES {
                return None;
            }
            Some(blob)
        }
        FileRef::Collection(collection) => {
            let n = usize::try_from(collection.len()).ok()?;
            if n == 0 || n > MAX_COLLECTION_FACES {
                return None;
            }
            let dir_end = 12usize.checked_add(n.checked_mul(4)?)?;
            let offsets_raw = data.get(12..dir_end)?;
            let mut unique_offsets: Vec<u32> = Vec::with_capacity(n);
            let mut total_axes = 0usize;
            for (i, chunk) in offsets_raw.as_chunks::<4>().0.iter().enumerate() {
                let off = u32::from_be_bytes(*chunk);
                if unique_offsets.contains(&off) {
                    continue;
                }
                let idx = u32::try_from(i).ok()?;
                let Ok(font) = collection.get(idx) else {
                    continue;
                };
                total_axes = total_axes.checked_add(font.axes().len())?;
                if total_axes > MAX_COLLECTION_AXES {
                    return None;
                }
                unique_offsets.push(off);
            }
            if unique_offsets.is_empty() {
                return None;
            }
            if unique_offsets.len() == n {
                return Some(blob);
            }
            let mut bytes = data.to_vec();
            bytes.get_mut(8..12)?.copy_from_slice(&(unique_offsets.len() as u32).to_be_bytes());
            for (slot, off) in unique_offsets.iter().enumerate() {
                let pos = 12 + slot * 4;
                bytes.get_mut(pos..pos + 4)?.copy_from_slice(&off.to_be_bytes());
            }
            Some(Blob::new(Arc::new(bytes)))
        }
    }
}

/// Every family name, typographic or legacy, the faces in `bytes` give.
fn family_names(bytes: &[u8]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for index in 0..u32::try_from(face_count(bytes)).unwrap_or(0) {
        let Ok(font) = skrifa::FontRef::from_index(bytes, index) else { continue };
        for id in [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME] {
            for name in font.localized_strings(id).map(|s| s.to_string()) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

/// The PostScript name of each named instance of `font`, in font order: the instance's own, or,
/// without one, the name Technical Note #5902 derives: the variations prefix (name 25, else
/// the typographic or legacy family name) and the subfamily name, each kept to ASCII letters and
/// digits, joined by a hyphen ("Inter-ExtraLight"). [`FontDb::select_named_face`] finds the
/// instance again by that name. A subfamily name with no ASCII letter or digit (a Japanese-only
/// name) derives none (`None`): every such instance would get the same bare "Inter-".
fn instance_postscript_names(font: &skrifa::FontRef<'_>) -> Vec<Option<String>> {
    let name = |id: StringId| font.localized_strings(id).english_or_first().map(|s| s.to_string()).filter(|s| !s.is_empty());
    let plain = |s: &str| s.chars().filter(char::is_ascii_alphanumeric).collect::<String>();
    let prefix = name(StringId::VARIATIONS_POSTSCRIPT_NAME_PREFIX)
        .or_else(|| name(StringId::TYPOGRAPHIC_FAMILY_NAME))
        .or_else(|| name(StringId::FAMILY_NAME))
        .map(|p| plain(&p))
        .unwrap_or_default();
    font.named_instances()
        .iter()
        .map(|instance| {
            instance.postscript_name_id().and_then(name).or_else(|| {
                let subfamily = plain(&name(instance.subfamily_name_id()).unwrap_or_default());
                (!subfamily.is_empty()).then(|| format!("{prefix}-{subfamily}"))
            })
        })
        .collect()
}

/// Make a collection expose only the requested face without rewriting any font tables.
/// TTC table offsets are absolute; changing its face directory preserves them verbatim.
fn isolated_face(blob: Blob<u8>, index: u32) -> Option<Blob<u8>> {
    match FileRef::new(blob.as_ref()).ok()? {
        FileRef::Font(_) => (index == 0).then_some(blob),
        FileRef::Collection(collection) => {
            collection.get(index).ok()?;
            // Bound a copy of untrusted font data. Ordinary single-face fonts need no copy.
            if blob.as_ref().len() > 256 * 1024 * 1024 {
                return None;
            }
            let offset = 12usize.checked_add(usize::try_from(index).ok()?.checked_mul(4)?)?;
            let face_offset: [u8; 4] = blob.as_ref().get(offset..offset.checked_add(4)?)?.try_into().ok()?;
            let mut bytes = blob.as_ref().to_vec();
            bytes.get_mut(8..12)?.copy_from_slice(&1u32.to_be_bytes());
            bytes.get_mut(12..16)?.copy_from_slice(&face_offset);
            Some(Blob::new(Arc::new(bytes)))
        }
    }
}

/// Standard subfamily label for a weight and slant when there is no installed face name.
pub fn fallback_style(weight: f32, italic: bool) -> String {
    let name = match weight.round() as i32 {
        ..=150 => "Thin",
        151..=250 => "ExtraLight",
        251..=350 => "Light",
        351..=450 => "Regular",
        451..=550 => "Medium",
        551..=650 => "SemiBold",
        651..=750 => "Bold",
        751..=850 => "ExtraBold",
        _ => "Black",
    };
    match (name, italic) {
        ("Regular", true) => "Italic".into(),
        (_, true) => format!("{name} Italic"),
        (_, false) => name.into(),
    }
}

/// Number of faces in a font file (1 for TTF/OTF, n for TTC/OTC, 0 if unreadable).
pub fn face_count(bytes: &[u8]) -> usize {
    match FileRef::new(bytes) {
        Ok(FileRef::Font(_)) => 1,
        Ok(FileRef::Collection(c)) => c.len() as usize,
        Err(_) => 0,
    }
}

// CamelCase style suffix of a name without a hyphen (`GmarketSansBold`). Only a capitalised word
// counts ("Daylight" keeps its "light"), and one after a vendor tag stays in a legacy family name
// (`ArialRoundedMTBold` is the family "Arial Rounded MT Bold").
fn split_trailing_style(ps: &str) -> (&str, &str) {
    let base = ps.trim_end_matches("MT").trim_end_matches("PS");
    let mut family = base;
    for suffix in ["Italic", "Oblique"] {
        if let Some(rest) = family.strip_suffix(suffix).filter(|s| !s.is_empty()) {
            family = rest;
            break;
        }
    }
    for suffix in [
        "ExtraLight",
        "UltraLight",
        "ExtraBold",
        "UltraBold",
        "SemiBold",
        "DemiBold",
        "Hairline",
        "Regular",
        "Medium",
        "Normal",
        "Heavy",
        "Black",
        "Light",
        "Thin",
        "Bold",
        "Demi",
    ] {
        if let Some(rest) = family.strip_suffix(suffix).filter(|s| !s.is_empty()) {
            family = rest;
            break;
        }
    }
    if family.len() < base.len() && !family.ends_with("MT") { (family, ps.get(family.len()..).unwrap_or("")) } else { (ps, "") }
}

/// Heuristic PostScript-name split: `MyriadPro-BoldIt` → ("Myriad Pro", 700, italic).
pub fn guess_from_postscript(ps: &str) -> ResolvedFont {
    // A vendor or family name may contain hyphens; start with the final face suffix.
    let (mut pro, mut style) = ps.rsplit_once('-').unwrap_or_else(|| split_trailing_style(ps));
    // Keep compound style suffixes the old heuristic understood, such as Bold-It.
    // Regular alone must not consume a family component named Bold or Black.
    if matches!(style.to_ascii_lowercase().as_str(), "it" | "italic" | "oblique")
        && let Some((family, weight)) = pro.rsplit_once('-')
        && matches!(
            weight.to_ascii_lowercase().as_str(),
            "thin"
                | "hairline"
                | "extralight"
                | "ultralight"
                | "light"
                | "regular"
                | "roman"
                | "book"
                | "medium"
                | "semibold"
                | "demibold"
                | "demi"
                | "bold"
                | "extrabold"
                | "ultrabold"
                | "heavy"
                | "black"
        )
    {
        pro = family;
        style = ps.strip_prefix(family).and_then(|s| s.strip_prefix('-')).unwrap_or(style);
    }
    let fam = pro.trim_end_matches("MT").trim_end_matches("PS").trim_end_matches("Std").trim_end_matches("Pro");
    let suffix = if pro.ends_with("Pro") {
        " Pro"
    } else if pro.ends_with("Std") {
        " Std"
    } else {
        ""
    };
    // Split camel case: "TimesNewRoman" → "Times New Roman".
    let mut family = String::new();
    let chars: Vec<char> = fam.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 && c.is_uppercase() && (chars[i - 1].is_lowercase() || chars.get(i + 1).is_some_and(|n| n.is_lowercase()) && chars[i - 1].is_uppercase()) {
            family.push(' ');
        }
        family.push(c);
    }
    family.push_str(suffix);
    let s = style.to_lowercase();
    let weight = if s.contains("thin") || s.contains("hairline") {
        100
    } else if s.contains("extralight") || s.contains("ultralight") {
        200
    } else if s.contains("light") {
        300
    } else if s.contains("medium") {
        500
    } else if s.contains("semibold") || s.contains("demibold") || s.contains("demi") {
        600
    } else if s.contains("extrabold") || s.contains("ultrabold") || s.contains("heavy") {
        800
    } else if s.contains("black") {
        900
    } else if s.contains("bold") {
        700
    } else {
        400
    };
    let italic = s.contains("italic") || s.ends_with("it") || s.contains("oblique");
    ResolvedFont { family: family.trim().to_string(), weight, italic, exact: false }
}

/// Whether `faces` has the face `style` names (all it names of PostScript name, style name, weight and
/// slant), so no other face of the family could be drawn instead.
fn holds_face(faces: &[FaceInfo], style: &photocraft_doc::text::CharStyle) -> bool {
    faces.iter().any(|f| {
        style.postscript_name.as_ref().is_none_or(|ps| f.has_postscript_name(ps))
            && (style.font_style.is_empty() || f.style.eq_ignore_ascii_case(&style.font_style))
            && f.spans(style.weight, style.italic)
    })
}

/// Set once the desktop app's Catalog scans on its own ([`start_catalog`]).
#[cfg(not(target_arch = "wasm32"))]
static CATALOG_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The fonts in the machine's font folders, the suite's font store and Windows' registry list,
/// without those only the font service knows ([`FontDb::load_system_fonts`]).
#[cfg(not(target_arch = "wasm32"))]
fn folder_catalog() -> &'static Catalog {
    static FOLDERS: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
    FOLDERS.get_or_init(|| Catalog::new(FontEnv::from_process()).with_font_service(false).with_registry(true))
}

/// What tells one installed file from another: its real path. On Windows, where resolving a path
/// opens the file, the path the Catalog gives, which lists each real file once.
#[cfg(not(target_arch = "wasm32"))]
fn file_key(path: &std::path::Path) -> std::path::PathBuf {
    if cfg!(windows) { path.to_string_lossy().to_lowercase().into() } else { path.canonicalize().unwrap_or_else(|_| path.to_path_buf()) }
}

/// The process's font Catalog: the fonts added at run time, the bundled ones and, where
/// [`shared`](crate::shared) scans them (`uses_system_fonts`), the installed ones. The engine,
/// the font picker and the Glyphs panel all read this one, so in tests they offer the same fixed
/// set whatever the machine has installed. It has the bundled and craft fonts from the first call on, so the font lists
/// are complete before the engine is built.
pub fn catalog() -> &'static Arc<Catalog> {
    static OFFERED: std::sync::OnceLock<Arc<Catalog>> = std::sync::OnceLock::new();
    OFFERED.get_or_init(|| {
        let catalog = if crate::uses_system_fonts() {
            Arc::clone(Catalog::global())
        } else {
            Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false))
        };
        for bytes in BUNDLED.iter().map(|(_, bytes)| bytes.as_slice()).chain(crate::craft_fonts::CRAFT_FONTS.iter().map(|f| f.bytes)) {
            let _ = catalog.add_static(bytes, Source::Bundled);
        }
        catalog
    })
}

/// Makes the [`catalog`], which has the bundled and craft fonts from its first use, for [`crate::shared`], whose database
/// registers them itself. Called before that database reads the Catalog, whose first scan then
/// indexes them along with the installed fonts: each font added after it rebuilds the whole index.
pub(crate) fn offer_bundled_fonts() {
    let _ = catalog();
}

/// The Catalog of the machine's installed fonts, for code that asks for them by name
/// ([`FontDb::load_system_fonts`]). The same Catalog as [`catalog`] where the shared engine scans
/// the installed fonts.
pub fn installed_catalog() -> &'static Arc<Catalog> {
    Catalog::global()
}

/// Starts the [`catalog`] for the desktop app, before its first window: the first scan on a
/// background thread, and a poll of the suite's font store, so a family the launcher installs
/// shows while the app runs. `wake` runs on a worker thread after a family was added, removed or
/// changed; the app then finds the update with [`FontDb::installed_update`].
#[cfg(not(target_arch = "wasm32"))]
pub fn start_catalog(wake: impl Fn() + Send + Sync + 'static) {
    use craft_font_catalog::app::{self, AppFonts};
    CATALOG_STARTED.store(true, Ordering::Relaxed);
    app::start(AppFonts { on_change: Some(Arc::new(move |_: &Catalog| wake())), ..AppFonts::default() });
}

/// For a window's activation once [`start_catalog`] ran: checks the font folders for changes on
/// a worker thread, without blocking.
#[cfg(not(target_arch = "wasm32"))]
pub fn catalog_activated() {
    craft_font_catalog::app::on_activated();
}

/// Fonts reserved for the system UI (PingFangUI.ttc among them). Core Text offers them, but
/// fontique can't draw their outlines (it works around PingFangUI for the same reason), so they
/// are not registered.
const MACOS_PRIVATE_FONTS: &str = "/System/Library/PrivateFrameworks";

/// Whether `path` is a macOS private UI font file, which no engine can draw.
fn is_private_font_path(path: &std::path::Path) -> bool {
    cfg!(target_os = "macos") && path.starts_with(MACOS_PRIVATE_FONTS)
}

/// Whether `face` comes from the machine's own fonts (not a served, embedded or bundled one).
#[cfg(not(target_arch = "wasm32"))]
fn is_installed_face(face: &craft_font_catalog::FaceInfo) -> bool {
    matches!(face.source, Source::System | Source::Store | Source::App)
}

/// The installed font files of the [`installed_catalog`] (waits for its first scan), each once by canonical
/// path, in the Catalog's order, without the macOS private UI fonts. The one selection every
/// consumer of the installed fonts (the shaper, the script fallbacks, the SVG renderer) uses.
#[cfg(not(target_arch = "wasm32"))]
pub fn installed_font_files() -> Vec<std::path::PathBuf> {
    new_font_files(installed_catalog().faces().iter().filter(|f| is_installed_face(f)), &mut HashSet::new())
}

/// The files of `faces` whose [`file_key`] isn't in `seen` yet (each added to it), in order,
/// without the macOS private UI fonts.
#[cfg(not(target_arch = "wasm32"))]
fn new_font_files<'a>(faces: impl Iterator<Item = &'a craft_font_catalog::FaceInfo>, seen: &mut HashSet<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for face in faces {
        let Some(path) = &face.path else { continue };
        if is_private_font_path(path) {
            continue;
        }
        if seen.insert(file_key(path)) {
            files.push(path.clone());
        }
    }
    files
}

/// A platform-private family (macOS names its UI faces with a leading '.'): never listed or
/// picked by default.
/// The localized family name among a font's `(name, language)` family-name records: the first
/// one in a language other than English that differs from `english` (the name the font menus
/// store). `None` when the font only names itself in English (most fonts).
pub fn localized_name(english: &str, names: &[(String, Option<String>)]) -> Option<String> {
    let is_english = |lang: &str| {
        let primary = lang.split(['-', '_']).next().unwrap_or(lang);
        primary.eq_ignore_ascii_case("en")
    };
    names
        .iter()
        .filter(|(name, lang)| lang.as_deref().is_some_and(|l| !l.is_empty() && !is_english(l)) && !name.trim().is_empty() && name != english)
        .map(|(name, _)| name.clone())
        .next()
}

pub fn is_hidden_family(name: &str) -> bool {
    name.starts_with('.')
}

#[cfg(not(target_arch = "wasm32"))]
mod waiting;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    /// A family the launcher installs into the font store while the app runs reaches the database
    /// once the catalog's generation moves, and no file registers twice.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_family_installed_into_the_store_reaches_the_database() {
        use craft_font_catalog::{FontEnv, Os};
        let family = "Zetbrains Test";
        let dir = std::env::temp_dir().join(format!("photocraft-store-test-{}", std::process::id()));
        let store = dir.join("store");
        std::fs::create_dir_all(&store).unwrap();
        let catalog = super::Catalog::new(FontEnv { os: Os::None, font_store: Some(store.clone()), ..FontEnv::default() }).with_font_service(false);
        let mut db = super::FontDb::new();
        db.system_loaded = true;
        db.load_installed(&catalog);
        assert!(db.installed_update_in(&catalog).is_none(), "nothing new yet");
        assert!(!db.has_family(family));

        let bytes = renamed_mono(family);
        std::fs::create_dir_all(store.join(family)).unwrap();
        std::fs::write(store.join(family).join("ZetbrainsTest-Regular.ttf"), &bytes).unwrap();
        catalog.rescan();

        let update = db.installed_update_in(&catalog).expect("the catalog changed");
        assert!(update.families.iter().any(|f| f == family), "{:?}", update.families);
        db.apply_installed_in(&catalog, update);
        assert!(db.has_family(family));
        assert!(db.installed_update_in(&catalog).is_none(), "applied");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// JetBrains Mono renamed in its name table (ASCII and UTF-16BE records) to a family of the same length.
    fn renamed_mono(family: &str) -> Vec<u8> {
        let mut bytes = super::JETBRAINS_MONO_REGULAR.clone();
        let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
        assert_eq!(family.len(), "JetBrains Mono".len());
        for (from, to) in [(b"JetBrains Mono".to_vec(), family.as_bytes().to_vec()), (utf16("JetBrains Mono"), utf16(family))] {
            let mut i = 0;
            while let Some(at) = bytes[i..].windows(from.len()).position(|w| w == from) {
                bytes[i + at..i + at + to.len()].copy_from_slice(&to);
                i += at + to.len();
            }
        }
        bytes
    }

    /// Text the font folders can draw doesn't wait for the font service. A family, a face or a
    /// character they lack does, and so does a list of the families; each then has what the service
    /// knows (#27729).
    #[test]
    fn the_font_service_is_asked_for_what_the_folders_lack() {
        use craft_font_catalog::{FontEnv, Os};
        use photocraft_doc::text::{CharStyle, TextRun};
        // One family in the folders, one only the service knows.
        let (folder, served) = ("Zetbrains Here", "Zetbrains Else");
        let dir = std::env::temp_dir().join(format!("photocraft-service-test-{}", std::process::id()));
        for (place, family) in [("folders", folder), ("elsewhere", served)] {
            std::fs::create_dir_all(dir.join(place)).unwrap();
            std::fs::write(dir.join(place).join("Regular.ttf"), renamed_mono(family)).unwrap();
        }
        let catalog = |root: &std::path::Path| {
            let env = FontEnv { os: Os::None, font_store: Some(root.to_path_buf()), ..FontEnv::default() };
            super::Catalog::new(env).with_font_service(false)
        };
        let engine = || {
            let all = std::sync::Arc::new(catalog(&dir));
            let mut engine = crate::TextEngine::new();
            engine.fonts.system_loaded = true;
            engine.fonts.load_folder_fonts(&catalog(&dir.join("folders")), std::sync::Arc::clone(&all));
            // The Catalog scans when it is first asked.
            (engine, move || all.completed_scans() > 0)
        };
        let layer = |text: &str, style: CharStyle| photocraft_doc::TextLayer {
            text: text.to_string(),
            runs: vec![TextRun { len: text.len(), style }],
            ..Default::default()
        };
        let named = |family: &str| CharStyle { font_family: family.to_string(), ..Default::default() };

        for (what, asks, text, style) in [
            ("the default family", false, "Name badge", named(super::DEFAULT_FAMILY)),
            ("no family", false, "Name badge", named("")),
            ("a bold, italic default family", false, "Name badge", CharStyle { weight: 700, italic: true, ..named(super::DEFAULT_FAMILY) }),
            ("a family in the folders", false, "Name badge", named(folder)),
            ("a family only the service knows", true, "Name badge", named(served)),
            ("a missing family", true, "Name badge", named("No Such Font")),
            ("a weight the folders lack", true, "Name badge", CharStyle { weight: 900, ..named(folder) }),
            ("a character the default family lacks", true, "\u{13000}", named(folder)),
        ] {
            let (mut engine, asked) = engine();
            let _ = engine.layout(&layer(text, style), 72.0);
            assert_eq!(asked(), asks, "{what}");
        }

        // Without Missing Glyph Protection the fallback families are never used: no ask for them.
        let (mut off, asked) = engine();
        off.fonts.set_missing_glyph_protection(false);
        let _ = off.layout(&layer("\u{13000}", named(super::DEFAULT_FAMILY)), 72.0);
        assert!(!asked(), "protection off");

        // More faces of the default family are there for the text that asked for them.
        std::fs::write(dir.join("elsewhere").join("Inter.ttf"), super::INTER_REGULAR.as_slice()).unwrap();
        let (mut late, asked) = engine();
        let _ = late.layout(&layer("\u{13000}", named(folder)), 72.0);
        assert!(asked() && !late.fonts.waiting.lists(super::DEFAULT_FAMILY));

        let (mut engine, asked) = engine();
        let before = engine.layout(&layer("Name badge", named(folder)), 72.0);
        assert!(!asked());
        let listed = engine.fonts.families();
        assert!(asked() && [folder, served].iter().all(|f| listed.iter().any(|l| l == f)), "{listed:?}");
        assert!(engine.fonts.has_family(served) && engine.fonts.faces(folder).len() == 1, "the registered file is not taken in twice");
        let after = engine.layout(&layer("Name badge", named(folder)), 72.0);
        assert_eq!(before.glyphs.iter().map(|g| g.id).collect::<Vec<_>>(), after.glyphs.iter().map(|g| g.id).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A variable face has every weight on its axis, so none of them sends a lookup to the font service.
    #[test]
    fn a_variable_face_holds_the_weights_on_its_axis() {
        use photocraft_doc::text::CharStyle;
        let mut db = super::FontDb::new();
        let mut face = db.known_faces(super::MONO_FAMILY).remove(0);
        let style = |weight| CharStyle { font_family: super::MONO_FAMILY.into(), weight, ..Default::default() };
        assert!(!super::holds_face(std::slice::from_ref(&face), &style(700)), "a regular face alone");
        face.axes = vec![("wght".into(), 100.0, 400.0, 800.0)];
        assert!(super::holds_face(std::slice::from_ref(&face), &style(700)));
        assert!(!super::holds_face(std::slice::from_ref(&face), &style(900)), "past the axis");
    }

    /// Each installed family's files are registered only when text needs them: by name, or for a
    /// character the default family lacks; a list of families takes in all of them (#27729).
    #[test]
    fn installed_files_register_when_text_needs_them() {
        use craft_font_catalog::{FontEnv, Os};
        use skrifa::MetadataProvider;
        // One plain family, and one of the fallback candidates.
        let (plain, fallback) = ("Zetbrains Lazy", "Noto Sans Thai");
        let dir = std::env::temp_dir().join(format!("photocraft-waiting-test-{}", std::process::id()));
        for family in [plain, fallback] {
            std::fs::create_dir_all(dir.join(family)).unwrap();
            std::fs::write(dir.join(family).join("Regular.ttf"), renamed_mono(family)).unwrap();
        }
        let catalog = super::Catalog::new(FontEnv { os: Os::None, font_store: Some(dir.clone()), ..FontEnv::default() }).with_font_service(false);
        let mut engine = crate::TextEngine::new();
        engine.fonts.system_loaded = true;
        engine.fonts.load_installed(&catalog);
        let registered = |engine: &crate::TextEngine, family: &str| !engine.fonts.waiting.lists(family);
        // A list registers every file (on an engine of its own, so the checks below see them wait).
        let mut listing = crate::TextEngine::new();
        listing.fonts.system_loaded = true;
        listing.fonts.load_installed(&catalog);
        let listed = listing.fonts.families();
        assert!(listed.iter().any(|f| f == plain) && listed.iter().any(|f| f == fallback), "{listed:?}");
        assert!(registered(&listing, plain) && registered(&listing, fallback), "a list takes in every file");

        let text = |text: &str, family: &str| {
            let mut layer = photocraft_doc::TextLayer { text: text.to_string(), ..Default::default() };
            let style = photocraft_doc::text::CharStyle { font_family: family.to_string(), ..Default::default() };
            layer.runs = vec![photocraft_doc::text::TextRun { len: text.len(), style }];
            layer
        };
        let _ = engine.layout(&text("Name badge", super::DEFAULT_FAMILY), 72.0);
        assert!(!registered(&engine, plain) && !registered(&engine, fallback), "plain Latin text needs neither");

        let _ = engine.layout(&text("Name badge", plain), 72.0);
        assert!(registered(&engine, plain), "the text names it");
        assert!(!registered(&engine, fallback));

        let mono = skrifa::FontRef::new(super::JETBRAINS_MONO_REGULAR.as_slice()).unwrap();
        let inter = skrifa::FontRef::new(super::INTER_REGULAR.as_slice()).unwrap();
        let only_mono = mono.charmap().mappings().filter_map(|(c, _)| char::from_u32(c)).find(|c| c.is_alphanumeric() && inter.charmap().map(*c).is_none());
        let only_mono = only_mono.expect("a letter only the fallback has");
        let layout = engine.layout(&text(&only_mono.to_string(), super::DEFAULT_FAMILY), 72.0);
        assert!(registered(&engine, fallback), "the default family lacks {only_mono:?}");
        assert!(layout.glyphs.iter().any(|g| g.id != 0), "the fallback draws {only_mono:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The Catalog lists a font the collection cannot load (no `cmap` table); the list of families
    /// holds only what the collection has, so a family that cannot draw is not offered.
    #[test]
    fn a_font_the_collection_rejects_is_not_listed() {
        use craft_font_catalog::{FontEnv, Os};
        let (good, rejected) = ("Zetbrains Fine", "Zetbrains Void");
        let dir = std::env::temp_dir().join(format!("photocraft-rejected-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Good.ttf"), renamed_mono(good)).unwrap();
        let mut bytes = renamed_mono(rejected);
        // The table directory follows the 12-byte header, 16 bytes a table.
        let tables = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
        let entry = (0..tables).map(|i| 12 + 16 * i).find(|&at| &bytes[at..at + 4] == b"cmap").expect("a cmap table");
        bytes[entry..entry + 4].copy_from_slice(b"cmaX");
        std::fs::write(dir.join("Void.ttf"), bytes).unwrap();
        let catalog = super::Catalog::new(FontEnv { os: Os::None, font_store: Some(dir.clone()), ..FontEnv::default() }).with_font_service(false);
        let mut engine = crate::TextEngine::new();
        engine.fonts.system_loaded = true;
        engine.fonts.load_installed(&catalog);
        assert!(engine.fonts.waiting.lists(rejected), "the Catalog lists it");
        let listed = engine.fonts.families();
        assert!(listed.iter().any(|f| f == good), "{listed:?}");
        assert!(!listed.iter().any(|f| f == rejected), "{listed:?}");
        assert!(engine.fonts.faces(rejected).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn coverage_pairs_variation_selectors_with_the_rendered_character() {
        use skrifa::charmap::MapVariant;
        use skrifa::raw::types::GlyphId;

        let nominal = |ch| matches!(ch, 'B' | 'S');
        let variant = |ch, selector| match (ch, selector) {
            ('\u{2764}', '\u{fe0f}') | ('S', '\u{fe0f}') => Some(MapVariant::Variant(GlyphId::new(2))),
            ('B', '\u{fe0e}') | ('X', '\u{fe0e}') => Some(MapVariant::UseDefault),
            ('\u{4e00}', '\u{e0100}') => Some(MapVariant::Variant(GlyphId::new(3))),
            _ => None,
        };
        // Neither the base nor the selector needs a nominal glyph when the font maps the sequence.
        assert!(super::covers_grapheme("\u{2764}\u{fe0f}", false, nominal, variant));
        assert!(super::covers_grapheme("\u{4e00}\u{e0100}", false, nominal, variant));
        assert!(!super::covers_grapheme("\u{2764}", false, nominal, variant));
        assert!(!super::covers_grapheme("B\u{fe0f}", false, nominal, variant));
        assert!(super::covers_grapheme("b\u{fe0e}", true, nominal, variant));
        assert!(super::covers_grapheme("\u{df}\u{fe0f}", true, nominal, variant));
        assert!(!super::covers_grapheme("X\u{fe0e}", false, nominal, variant));
    }

    #[test]
    fn hidden_families_sort_last_and_are_not_listed() {
        assert!(super::is_hidden_family(".Hiragino Kaku Gothic Interface"));
        assert!(!super::is_hidden_family("Hiragino Sans"));
        let mut v = [".Hiragino Kaku Gothic Interface".to_string(), "Hiragino Kaku Gothic ProN".to_string()];
        v.sort_by_key(|n| (super::is_hidden_family(n), n.to_lowercase()));
        assert_eq!(v[0], "Hiragino Kaku Gothic ProN");
    }

    /// The bundled UI fonts cover Czech (the `cs` UI language) on their own: every letter with a
    /// diacritic and the Czech quotation marks, so no system fallback font is needed.
    #[test]
    fn bundled_fonts_cover_czech() {
        use skrifa::MetadataProvider;
        let czech = "aábcčdďeéěfghiíjklmnňoópqrřsštťuúůvwxyýzž„“";
        let letters: String = czech.chars().chain(czech.chars().flat_map(char::to_uppercase)).collect();
        for (name, bytes) in super::BUNDLED {
            let font = skrifa::FontRef::new(bytes.as_slice()).expect("bundled font parses");
            let cmap = font.charmap();
            let missing: String = letters.chars().filter(|c| cmap.map(*c).is_none_or(|g| g.to_u32() == 0)).collect();
            assert!(missing.is_empty(), "{name} lacks Czech glyphs: {missing}");
        }
    }

    /// The bundled UI fonts cover French (the `fr` UI language) on their own: every accented
    /// letter, the ligatures, the guillemets and the no-break space used before `: ; ? !`.
    #[test]
    fn bundled_fonts_cover_french() {
        use skrifa::MetadataProvider;
        let french = "àâæçéèêëîïôœùûüÿ";
        let letters: String = french.chars().chain(french.chars().flat_map(char::to_uppercase)).chain("«»\u{a0}’".chars()).collect();
        for (name, bytes) in super::BUNDLED {
            let font = skrifa::FontRef::new(bytes.as_slice()).expect("bundled font parses");
            let cmap = font.charmap();
            let missing: String = letters.chars().filter(|c| cmap.map(*c).is_none_or(|g| g.to_u32() == 0)).collect();
            assert!(missing.is_empty(), "{name} lacks French glyphs: {missing:?}");
        }
    }

    /// The deflated fonts in the binary inflate to exactly the files in `assets/fonts`.
    #[test]
    fn bundled_fonts_inflate_to_their_files() {
        let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
        let dir = std::path::Path::new(&manifest_dir).join("../../assets/fonts");
        for (name, bytes) in super::BUNDLED {
            assert_eq!(bytes.as_slice(), std::fs::read(dir.join(name)).unwrap(), "{name}");
        }
    }

    /// Corrupt or oversized font data gives no font, not a panic.
    #[test]
    fn corrupt_bundled_font_data_gives_no_font() {
        assert!(super::inflate_font(b"\xff\xff not deflate").is_empty());
        assert!(super::inflate_font(b"").is_empty());
        let mut db = super::FontDb::new();
        assert!(db.register_font_data(super::inflate_font(b"\x00garbage")).is_empty());
    }

    fn names(v: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        v.iter().map(|(n, l)| (n.to_string(), l.map(str::to_string))).collect()
    }

    /// Show Font Names in English off: a CJK font's native family name is its menu label.
    #[test]
    fn localized_name_picks_the_first_non_english_family_name() {
        let ms_gothic = names(&[("MS Gothic", Some("en-US")), ("ＭＳ ゴシック", Some("ja-JP"))]);
        assert_eq!(super::localized_name("MS Gothic", &ms_gothic).as_deref(), Some("ＭＳ ゴシック"));
        let yahei = names(&[("Microsoft YaHei", Some("en")), ("微软雅黑", Some("zh-CN")), ("微軟雅黑", Some("zh-TW"))]);
        assert_eq!(super::localized_name("Microsoft YaHei", &yahei).as_deref(), Some("微软雅黑"));
        // English-only fonts, other English locales, unknown languages and copies of the English
        // name give no localized name.
        assert_eq!(super::localized_name("Arial", &names(&[("Arial", Some("en-US"))])), None);
        assert_eq!(super::localized_name("Arial", &names(&[("Arial", Some("en-GB")), ("Arial", Some("de-DE"))])), None);
        assert_eq!(super::localized_name("X", &names(&[("Y", None), ("  ", Some("ja-JP"))])), None);
        assert_eq!(super::localized_name("X", &[]), None);
    }

    /// The engine lists every family the Catalog lists from a readable, drawable file, so the
    /// font picker and the engine offer the same fonts (#6683).
    #[test]
    fn every_catalog_family_is_listed() {
        let mut offered: Vec<String> = super::installed_catalog()
            .faces()
            .iter()
            .filter(|f| matches!(f.source, super::Source::System | super::Source::Store | super::Source::App))
            .filter(|f| !super::is_hidden_family(&f.family))
            .filter(|f| f.path.as_deref().is_some_and(|p| p.is_file() && !super::is_private_font_path(p)))
            .map(|f| f.family.clone())
            .collect();
        offered.sort();
        offered.dedup();
        if offered.is_empty() {
            eprintln!("skipped: no installed font files");
            return;
        }
        let listed = super::FontDb::with_system_fonts().families();
        let missing: Vec<&String> = offered.iter().filter(|n| !listed.contains(n)).collect();
        assert!(missing.is_empty(), "the Catalog lists these families, the font list lacks them: {missing:?}");
    }

    /// Covered text (including control characters like `\n` and `\t`) produces no missing-glyph
    /// entries, while uncovered glyphs report contiguous byte ranges with the resolved fallback
    /// family and PostScript name (or `None` for `.notdef`), and multi-run fonts / caps are
    /// checked per run (#35374).
    #[test]
    fn missing_glyph_runs_reports_fallback_faces_and_notdef() {
        use photocraft_doc::TextLayer;
        use photocraft_doc::text::{Caps, CharStyle, TextRun};

        let mut db = super::FontDb::new();

        // All covered in JetBrains Mono (including control chars).
        let covered = TextLayer { text: "Hello\nWorld\t123".into(), font_family: super::MONO_FAMILY.into(), ..Default::default() };
        assert!(db.missing_glyph_runs(&covered).is_empty());

        // `\u{250}` and `\u{03d0}` are in bundled Inter but not JetBrains Mono; `\u{f0000}` is
        // unmapped in every bundled font (`.notdef`). Adjacent missing glyphs with the same
        // fallback merge into one range.
        let text = "A \u{250}\u{03d0} \u{f0000} Z".to_string();
        let layer = TextLayer { text: text.clone(), font_family: super::MONO_FAMILY.into(), ..Default::default() };
        let runs = db.missing_glyph_runs(&layer);
        assert_eq!(runs.len(), 2, "{runs:?}");
        assert_eq!(&text[runs[0].range.clone()], "\u{250}\u{03d0}");
        assert_eq!(runs[0].requested_font, super::MONO_FAMILY);
        assert_eq!(runs[0].fallback_family.as_deref(), Some(super::DEFAULT_FAMILY));
        assert_eq!(runs[0].fallback_postscript_name.as_deref(), Some("Inter-Regular"));
        assert_eq!(&text[runs[1].range.clone()], "\u{f0000}");
        assert_eq!(runs[1].requested_font, super::MONO_FAMILY);
        assert_eq!(runs[1].fallback_family, None);
        assert_eq!(runs[1].fallback_postscript_name, None);

        // Multi-run text: `\u{250}` is missing in the JetBrains Mono run, covered in the Inter run.
        let multi_text = "A\u{250}B\u{250}".to_string();
        let split = "A\u{250}".len();
        let multi = TextLayer {
            text: multi_text.clone(),
            font_family: super::MONO_FAMILY.into(),
            runs: vec![
                TextRun { len: split, style: CharStyle { font_family: super::MONO_FAMILY.into(), ..Default::default() } },
                TextRun { len: multi_text.len() - split, style: CharStyle { font_family: super::DEFAULT_FAMILY.into(), ..Default::default() } },
            ],
            ..Default::default()
        };
        let multi_runs = db.missing_glyph_runs(&multi);
        assert_eq!(multi_runs.len(), 1, "{multi_runs:?}");
        assert_eq!(&multi_text[multi_runs[0].range.clone()], "\u{250}");
        assert_eq!(multi_runs[0].range.start, 1);
        assert_eq!(multi_runs[0].requested_font, super::MONO_FAMILY);
        assert_eq!(multi_runs[0].fallback_family.as_deref(), Some(super::DEFAULT_FAMILY));

        // Caps::AllCaps maps `\u{03d0}` to capital Beta, which JetBrains Mono covers.
        let caps_layer = TextLayer {
            text: "\u{03d0}".into(),
            font_family: super::MONO_FAMILY.into(),
            runs: vec![TextRun {
                len: "\u{03d0}".len(),
                style: CharStyle { font_family: super::MONO_FAMILY.into(), caps: Caps::AllCaps, ..Default::default() },
            }],
            ..Default::default()
        };
        assert!(db.missing_glyph_runs(&caps_layer).is_empty());
    }

    /// Combining marks following control characters are checked independently while CRLF stays
    /// grouped as a single control span (#35374).
    #[test]
    fn missing_glyph_runs_separates_combining_marks_from_control_chars() {
        use photocraft_doc::TextLayer;

        assert_eq!(super::grapheme_spans("\r\n\u{1ab0}"), vec![(0, 2), (2, 5)]);
        assert_eq!(super::grapheme_spans("\n\u{1ab0}"), vec![(0, 1), (1, 4)]);

        let mut db = super::FontDb::new();
        let text = "\n\u{1ab0}".to_string();
        let layer = TextLayer { text: text.clone(), font_family: super::DEFAULT_FAMILY.into(), ..Default::default() };
        let runs = db.missing_glyph_runs(&layer);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs[0].range, 1..text.len());
        assert_eq!(&text[runs[0].range.clone()], "\u{1ab0}");
    }

    /// PostScript face adoption and resolved weight/slant match layout shaping, while preserving
    /// the original requested family name (#35374).
    #[test]
    fn missing_glyph_runs_adopts_postscript_face_and_resolved_weight() {
        use photocraft_doc::TextLayer;
        use photocraft_doc::text::{CharStyle, TextRun};

        let mut db = super::FontDb::new();

        // Requested family is Inter, but PostScript name adopts JetBrainsMono-Regular which lacks
        // `\u{0250}`, so layout falls back to Inter-Regular while keeping `requested_font = "Inter"`.
        let adopted = TextLayer {
            text: "\u{0250}".into(),
            font_family: super::DEFAULT_FAMILY.into(),
            runs: vec![TextRun {
                len: "\u{0250}".len(),
                style: CharStyle { font_family: super::DEFAULT_FAMILY.into(), postscript_name: Some("JetBrainsMono-Regular".into()), ..Default::default() },
            }],
            ..Default::default()
        };
        let runs = db.missing_glyph_runs(&adopted);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs[0].requested_font, super::DEFAULT_FAMILY);
        assert_eq!(runs[0].fallback_family.as_deref(), Some(super::DEFAULT_FAMILY));
        assert_eq!(runs[0].fallback_postscript_name.as_deref(), Some("Inter-Regular"));

        // Requested weight is 700, but `postscript_name` pins JetBrainsMono-Regular (weight 400),
        // so fallback matching uses resolved weight 400 (`Inter-Regular`, not `Inter-SemiBold`).
        let pinned_weight = TextLayer {
            text: "\u{0250}".into(),
            font_family: super::MONO_FAMILY.into(),
            runs: vec![TextRun {
                len: "\u{0250}".len(),
                style: CharStyle {
                    font_family: super::MONO_FAMILY.into(),
                    weight: 700,
                    postscript_name: Some("JetBrainsMono-Regular".into()),
                    ..Default::default()
                },
            }],
            ..Default::default()
        };
        let runs = db.missing_glyph_runs(&pinned_weight);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs[0].fallback_family.as_deref(), Some(super::DEFAULT_FAMILY));
        assert_eq!(runs[0].fallback_postscript_name.as_deref(), Some("Inter-Regular"));
    }

    /// Invisible joiners (U+200C, U+200D, U+2060) have no ink of their own and do not cause
    /// covered clusters to be reported missing, while clusters with an unmapped base character
    /// followed by a joiner are still reported (#35374).
    #[test]
    fn missing_glyph_runs_exempts_invisible_joiners_only() {
        use photocraft_doc::TextLayer;

        let mut db = super::FontDb::new();
        for text in ["A\u{200d}A", "A\u{200c}A", "A\u{2060}A"] {
            let layer = TextLayer { text: text.into(), font_family: super::MONO_FAMILY.into(), ..Default::default() };
            assert!(db.missing_glyph_runs(&layer).is_empty(), "{text:?} should not be reported missing");
        }

        // Unmapped base character followed by a joiner is still reported as one cluster.
        let unmapped = "\u{f0000}\u{200d}".to_string();
        let layer = TextLayer { text: unmapped.clone(), font_family: super::MONO_FAMILY.into(), ..Default::default() };
        let runs = db.missing_glyph_runs(&layer);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs[0].range, 0..unmapped.len());
        assert_eq!(runs[0].fallback_family, None);

        // Fallback-covered base character followed by a joiner resolves to its fallback face.
        let fallback_joined = "\u{0250}\u{200d}".to_string();
        let layer = TextLayer { text: fallback_joined.clone(), font_family: super::MONO_FAMILY.into(), ..Default::default() };
        let runs = db.missing_glyph_runs(&layer);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs[0].range, 0..fallback_joined.len());
        assert_eq!(runs[0].fallback_family.as_deref(), Some(super::DEFAULT_FAMILY));
    }

    /// Digit styles and per-paragraph contextual digit context are applied before checking
    /// coverage, while reported ranges preserve original text byte offsets (#35374).
    #[test]
    fn missing_glyph_runs_checks_styled_digits_with_paragraph_context() {
        use photocraft_doc::TextLayer;
        use photocraft_doc::text::{CharStyle, Digits, TextRun};

        let mut db = super::FontDb::new();

        // ASCII `1` styled as Devanagari renders U+0967, which JetBrains Mono does not cover.
        let devanagari = TextLayer {
            text: "1".into(),
            font_family: super::MONO_FAMILY.into(),
            runs: vec![TextRun { len: 1, style: CharStyle { font_family: super::MONO_FAMILY.into(), digits: Digits::Devanagari, ..Default::default() } }],
            ..Default::default()
        };
        let runs = db.missing_glyph_runs(&devanagari);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs[0].range, 0..1);
        assert_eq!(runs[0].requested_font, super::MONO_FAMILY);

        // Devanagari U+0967 styled as Western renders covered ASCII `1`.
        let western = TextLayer {
            text: "\u{0967}".into(),
            font_family: super::MONO_FAMILY.into(),
            runs: vec![TextRun {
                len: "\u{0967}".len(),
                style: CharStyle { font_family: super::MONO_FAMILY.into(), digits: Digits::Western, ..Default::default() },
            }],
            ..Default::default()
        };
        assert!(db.missing_glyph_runs(&western).is_empty());

        // Contextual digits: after Devanagari `\u{0915}`, `1` renders as U+0967 (missing),
        // while after a paragraph break `\n`, context resets so `1` renders as Western `1` (covered).
        let text = "\u{0915} 1\n1".to_string();
        let contextual = TextLayer {
            text: text.clone(),
            font_family: super::MONO_FAMILY.into(),
            runs: vec![TextRun {
                len: text.len(),
                style: CharStyle { font_family: super::MONO_FAMILY.into(), digits: Digits::Contextual, ..Default::default() },
            }],
            ..Default::default()
        };
        let runs = db.missing_glyph_runs(&contextual);
        // `\u{0915}` is missing at 0..3, space is covered, first `1` is missing at 4..5, second `1` is covered.
        let reported: Vec<&str> = runs.iter().map(|r| &text[r.range.clone()]).collect();
        assert_eq!(reported, vec!["\u{0915}", "1"], "{runs:?}");
        assert_eq!(runs[1].range, 4..5);
    }

    /// Serif runs reorder Japanese craft-font fallbacks with `mincho_first`, matching layout (#35374).
    #[test]
    fn missing_glyph_runs_applies_mincho_first_for_serif_runs() {
        use photocraft_doc::TextLayer;

        let fams = crate::craft_fonts::japanese_families();
        let has_gothic = fams.iter().any(|f| !f.contains("Mincho"));
        let has_mincho = fams.iter().any(|f| f.contains("Mincho"));
        if !(has_gothic && has_mincho) {
            eprintln!("skipped: built without both Gothic and Mincho craft-fonts");
            return;
        }
        let mut db = super::FontDb::new();
        let serif = TextLayer { text: "日".into(), font_family: "Example Serif".into(), ..Default::default() };
        let sans = TextLayer { text: "日".into(), font_family: "Example Sans".into(), ..Default::default() };
        let serif_runs = db.missing_glyph_runs(&serif);
        let sans_runs = db.missing_glyph_runs(&sans);
        assert_eq!(serif_runs.len(), 1, "{serif_runs:?}");
        assert_eq!(sans_runs.len(), 1, "{sans_runs:?}");
        assert!(serif_runs[0].fallback_family.as_deref().is_some_and(|f| f.contains("Mincho")), "{serif_runs:?}");
        assert!(sans_runs[0].fallback_family.as_deref().is_some_and(|f| !f.contains("Mincho")), "{sans_runs:?}");
    }
}

#[cfg(test)]
mod font_names_tests;
