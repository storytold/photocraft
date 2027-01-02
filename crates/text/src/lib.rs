//! PhotoCraft's type engine.
//!
//! * [`fonts::FontDb`]: bundled fonts (Inter, JetBrains Mono; always available, including on the
//!   web), optional system fonts from platform directory scans plus Fontconfig's Linux file list,
//!   user font data, TrueType collections, PostScript-name lookup. Builds made with the optional
//!   craft-fonts input
//!   (`CRAFT_FONTS_DIR`, see [`craft_fonts`]) also carry its fonts of every script (a single-face
//!   file under its manifest family name); the ones the fallback lists name are fallbacks.
//! * [`layout`]: shaping and line layout with [parley] (HarfRust shaping, bidi, line breaking),
//!   point and paragraph (box) text, per-run styles, Photoshop leading/indent/spacing rules.
//! * [`render`]: anti-aliased rasterization (exact-area accumulation, f32 coverage) into a
//!   [`photocraft_raster::Surface`] at any depth and colour model.
//! * [`psd`]: the PSD `TySh` block and its `EngineData` (text, fonts, runs, paragraphs, box).
//!
//! The usual entry point is [`TextEngine::render_layer`], which refreshes a
//! [`photocraft_doc::TextLayer`]'s cache from its style model.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod area;
mod bitmap_glyphs;
pub mod cjk;
mod color_glyphs;
pub mod craft_fonts;
mod cut_text;
mod digits;
#[cfg(test)]
mod digits_tests;
mod embolden;
#[cfg(test)]
mod first_baseline_tests;
// The EngineData syntax of type layers is PSD format code: it lives in craft-psd.
pub use craft_psd::engine_data;
pub mod font_class;
pub mod fonts;
pub mod glyphs;
#[cfg(test)]
mod justification_spacing_values_tests;
#[cfg(test)]
mod justified_line_limits_tests;
#[cfg(test)]
mod justify_all_tests;
pub mod layout;
pub mod match_font;
#[cfg(test)]
mod match_font_recognition_tests;
pub mod opentype_features;
#[cfg(test)]
mod opentype_features_per_language_tests;
mod opentype_language_tags;
pub mod optical;
pub mod psd;
mod psd_path;
pub mod psd_styles;
pub mod raster;
pub mod render;
mod script_ranges;
pub mod scripts;
pub mod served;
pub mod spell;
pub mod warp;

use photocraft_color::PixelFormat;
use photocraft_doc::TextLayer;

pub use craft_fonts::{CRAFT_FONTS, CraftFont};
pub use cut_text::CutText;
pub use font_class::{FamilyTraits, FontClass, FontFormat};
pub use fonts::{FaceInfo, FontDb, ResolvedFont};
pub use layout::{
    ClusterInfo, LineInfo, PlacedGlyph, TextLayout, byte_index, char_index, hit_char, hit_char_on_line, line_edge, line_index, line_step, text_point_inside,
    text_point_on_line, word_boundary,
};
pub use render::Rendered;

/// Font database + layout context. Create once and reuse (font loading and shaping caches).
pub struct TextEngine {
    pub fonts: FontDb,
    layouter: layout::Layouter,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    /// Bundled fonts only: deterministic output (tests, web).
    pub fn new() -> Self {
        Self { fonts: FontDb::new(), layouter: layout::Layouter::new() }
    }

    /// The four bundled faces alone, without the craft-fonts of the build: a search that compares every face
    /// (`match_font`) is quick in it. For tests.
    #[doc(hidden)]
    pub fn with_bundled_faces_only() -> Self {
        let mut engine = Self::new();
        engine.fonts.fcx.collection.clear();
        for (_, bytes) in fonts::BUNDLED {
            engine.fonts.register_font_data(bytes.to_vec());
        }
        engine
    }

    /// Bundled plus installed system fonts (native desktop).
    pub fn with_system_fonts() -> Self {
        Self { fonts: FontDb::with_system_fonts(), layouter: layout::Layouter::new() }
    }

    /// Lays out a text layer (text space: pixels, before `layer.transform`).
    pub fn layout(&mut self, layer: &TextLayer, dpi: f32) -> TextLayout {
        self.layouter.layout(&mut self.fonts, layer, dpi)
    }

    /// Whether `layer` is drawn in the Dynamic Text Block layout. Without a text box, on a path, or
    /// with very long text a Block layer is drawn as ordinary type.
    pub fn fits_block(layer: &TextLayer) -> bool {
        layout::block::fits_block(layer)
    }

    /// How tall (vertical type: wide) a Dynamic Text Block layer's text is, in text-space pixels,
    /// when it keeps its line breaks, spans its box and has the spacing `dynamic`. `None` for a
    /// layer that is laid out as ordinary type.
    pub fn block_extent(&mut self, layer: &TextLayer, dynamic: photocraft_doc::text::DynamicText, dpi: f32) -> Option<f32> {
        self.layouter.block_extent(&mut self.fonts, layer, dynamic, dpi)
    }

    /// Kerning (1/1000 em) between the character starting at byte `at` and the next one, as
    /// laid out: the manual kern, or the automatic (metrics / optical) kerning of the pair.
    /// `None` when there is no such pair on one line.
    pub fn pair_kerning(&mut self, layer: &TextLayer, dpi: f32, at: usize) -> Option<f32> {
        let runs = layer.char_runs();
        let ch = layer.text.get(at..)?.chars().next()?;
        let next = at + ch.len_utf8();
        if ch == '\n' || ch == '\r' || layer.text.get(next..)?.chars().next().is_none_or(|c| c == '\n' || c == '\r') {
            return None;
        }
        let gap = |l: &TextLayout| {
            let a = l.clusters.iter().find(|c| c.range.start == at)?;
            let b = l.clusters.iter().find(|c| c.range.start == next)?;
            (a.line == b.line && !a.rtl).then_some(b.x - a.x)
        };
        let laid = gap(&self.layout(layer, dpi))?;
        // Measured on unwrapped copies when the text wraps (box or area type): unkerning the
        // character can widen it (a Japanese character in Metrics loses its proportional width)
        // and push the pair onto two lines, although it sits on one as laid out.
        let wraps = matches!(layer.shape, photocraft_doc::text::TextShape::Box { .. } | photocraft_doc::text::TextShape::Area { .. });
        let unwrapped = |mut l: TextLayer| {
            if wraps {
                l.shape = photocraft_doc::text::TextShape::Point;
            }
            l
        };
        let with = if wraps { gap(&self.layout(&unwrapped(layer.clone()), dpi))? } else { laid };
        // Em of the pair's first character (px).
        let mut acc = 0;
        let style_run = runs.iter().find(|r| {
            acc += r.len;
            at < acc
        })?;
        let em = style_run.style.size_pt * if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
        if em.is_nan() || em <= 0.0 {
            return None;
        }
        // The same layer with the pair's first character unkerned.
        let mut plain = layer.clone();
        plain.runs = Vec::with_capacity(runs.len() + 2);
        let mut start = 0;
        for r in runs {
            let end = start + r.len;
            let mut push = |s: usize, e: usize, unkern: bool| {
                if e > s {
                    let mut style = r.style.clone();
                    if unkern {
                        style.kerning = photocraft_doc::text::Kerning::Off;
                        style.kern = 0.0;
                    }
                    plain.runs.push(photocraft_doc::text::TextRun { len: e - s, style });
                }
            };
            push(start, at.clamp(start, end), false);
            push(at.clamp(start, end), next.clamp(start, end), true);
            push(next.clamp(start, end), end, false);
            start = end;
        }
        let without = gap(&self.layout(&unwrapped(plain), dpi))?;
        let k = (with - without) / em * 1000.0;
        k.is_finite().then_some(k)
    }

    /// Lays out and rasterizes a text layer into document space.
    pub fn render(&mut self, layer: &TextLayer, dpi: f32, format: PixelFormat) -> (TextLayout, Rendered) {
        let l = self.layout(layer, dpi);
        let warp = render::layout_deform(&l, layer);
        let r = render::rasterize_warped(&l, &layer.transform, format, layer.antialias, warp.as_ref());
        (l, r)
    }

    /// Lays out and rasterizes a text layer, returning its ink bounds on a render refusal.
    /// A successful render may be empty, for instance for whitespace-only text.
    pub fn render_checked(&mut self, layer: &TextLayer, dpi: f32, format: PixelFormat) -> Result<(TextLayout, Rendered), photocraft_geom::Rect> {
        let layout = self.layout(layer, dpi);
        let warp = render::layout_deform(&layout, layer);
        let rendered = render::rasterize_checked(&layout, &layer.transform, format, layer.antialias, warp.as_ref())?;
        Ok((layout, rendered))
    }

    /// Checks the text redraw at a proposed placement without allocating its raster.
    /// An error carries the ink rectangle that exceeded the renderer's limits.
    pub fn check_render_limits(
        &mut self,
        layer: &TextLayer,
        dpi: f32,
        format: PixelFormat,
        transform: &photocraft_geom::Affine,
    ) -> Result<(), photocraft_geom::Rect> {
        let layout = self.layout(layer, dpi);
        let warp = render::layout_deform(&layout, layer);
        render::check_raster_limits(&layout, transform, format, warp.as_ref())
    }

    /// Re-renders `layer.cache` from its model. Returns the document-space rectangle drawn.
    pub fn render_layer(&mut self, layer: &mut TextLayer, dpi: f32, format: PixelFormat) -> photocraft_geom::Rect {
        let (_, r) = self.render(layer, dpi, format);
        layer.cache = Some(r.surface);
        r.rect
    }

    /// Registers font bytes (for example a font embedded in an imported PDF) for later layout.
    /// Returns the family names the font provides, best first.
    pub fn register_font_data(&mut self, bytes: Vec<u8>) -> Vec<String> {
        self.fonts.register_font_data(bytes)
    }

    /// [`Self::register_font_data`] under `family`, which cannot shadow an installed family.
    pub fn register_font_data_as(&mut self, bytes: Vec<u8>, family: &str) -> Vec<String> {
        self.fonts.register_font_data_as(bytes, family)
    }

    /// Whether `family` is available to this engine.
    pub fn has_family(&mut self, family: &str) -> bool {
        self.fonts.has_family(family)
    }
}

static SHARED: warm::Warm<std::sync::Mutex<TextEngine>> = warm::Warm::new();

/// The environment variable that turns the installed fonts off, whatever its value.
const NO_SYSTEM_FONTS_ENV: &str = "PHOTOCRAFT_NO_SYSTEM_FONTS";
/// Set by [`turn_system_fonts_off`].
static SYSTEM_FONTS_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Draws text with the bundled fonts only, as the variable `PHOTOCRAFT_NO_SYSTEM_FONTS` does (the
/// CLI's `--no-system-fonts`). Call it before anything asks for a font.
pub fn turn_system_fonts_off() {
    SYSTEM_FONTS_OFF.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the user turned the installed fonts off, by [`turn_system_fonts_off`] or the variable.
pub fn system_fonts_off() -> bool {
    SYSTEM_FONTS_OFF.load(std::sync::atomic::Ordering::Relaxed) || std::env::var_os(NO_SYSTEM_FONTS_ENV).is_some()
}

/// Whether [`shared`] scans the installed fonts (native builds, outside tests, unless
/// [`system_fonts_off`]). Without the scan it is cheap to build.
fn uses_system_fonts() -> bool {
    !system_fonts_off() && scans_system_fonts(cfg!(not(target_arch = "wasm32")) && !cfg!(test), |name| std::env::var_os(name).is_some())
}

/// [`uses_system_fonts`] for a native build outside this crate's own tests (`native`) and the
/// environment variables that are set (`set`).
///
/// `cfg!(test)` only covers this crate's tests: every other crate's test binaries link this crate
/// as a normal dependency. Test processes run by cargo-nextest (`NEXTEST` set; CI runs every test
/// that way) skip the scan as well. Each test is its own process there, so the background scan
/// (on Windows also a `reg.exe` child for the UI locale) would repeat thousands of times beside
/// the GPU tests, and tests would depend on the fonts the machine has installed (#15377). Tests
/// that want installed fonts build their own engine with [`TextEngine::with_system_fonts`].
fn scans_system_fonts(native: bool, set: impl Fn(&str) -> bool) -> bool {
    native && !set(NO_SYSTEM_FONTS_ENV) && !set("NEXTEST")
}

fn new_shared() -> std::sync::Mutex<TextEngine> {
    fonts::offer_bundled_fonts();
    let mut engine = if uses_system_fonts() { TextEngine::with_system_fonts() } else { TextEngine::new() };
    engine.fonts.mark_shared();
    std::sync::Mutex::new(engine)
}

/// A process-wide engine for callers without their own (bundled fonts only on the web; bundled
/// plus system fonts elsewhere). Locking is cheap relative to layout. The first call scans the
/// installed fonts and blocks until that is done (or until [`warm_shared`]'s scan finishes), so
/// code that runs every UI frame uses [`try_shared`] instead.
pub fn shared() -> &'static std::sync::Mutex<TextEngine> {
    with_first_setting(SHARED.get_or_init(new_shared))
}

/// A new engine with the fonts [`shared`] starts with (bundled, plus the installed fonts where it
/// reads them), for work on a thread of its own that must not hold the shared engine's lock (Match
/// Font's search, [`match_font::MatchFontJob`]).
pub fn engine_like_shared() -> TextEngine {
    if uses_system_fonts() { TextEngine::with_system_fonts() } else { TextEngine::new() }
}

/// [`shared`] without blocking: `None` while the system font scan is still running on its
/// background thread (started here if [`warm_shared`] has not started it yet). Without system
/// fonts (web, tests) the engine is cheap and this always returns it.
pub fn try_shared() -> Option<&'static std::sync::Mutex<TextEngine>> {
    SHARED.try_get(new_shared, uses_system_fonts()).map(with_first_setting)
}

/// [`shared`] if it is built already; builds and scans nothing. For code that only watches the engine's fonts for changes.
pub fn shared_if_built() -> Option<&'static std::sync::Mutex<TextEngine>> {
    SHARED.get().map(with_first_setting)
}

/// Preferences › Type › Enable Missing Glyph Protection for [`shared`]; `None` until it is set. A setting made before
/// the engine is built waits here for [`with_first_setting`].
static WANT_GLYPH_PROTECTION: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

/// Gives the built engine the setting made last. The setting is read under the engine's lock, so the newest one wins.
fn apply_glyph_protection(engine: &std::sync::Mutex<TextEngine>) {
    let mut e = engine.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let want = *WANT_GLYPH_PROTECTION.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(on) = want {
        e.fonts.set_missing_glyph_protection(on);
    }
}

/// The engine as its first reader takes it: with the setting made before it was built. Every reader comes through
/// here after the build, and a setting made from then on finds the engine built, so none is lost between the two.
fn with_first_setting(engine: &'static std::sync::Mutex<TextEngine>) -> &'static std::sync::Mutex<TextEngine> {
    static APPLIED: std::sync::Once = std::sync::Once::new();
    APPLIED.call_once(|| apply_glyph_protection(engine));
    engine
}

/// Sets [`shared`]'s missing-glyph protection without waiting for the system font scan (#4519): now when the engine is
/// built, else when its first reader takes it. Called from the UI thread at launch and on every preferences change,
/// where [`shared`] would block until the scan is done. Where the engine scans the installed fonts this starts the
/// scan; without one it leaves the engine to its first reader, so a session that lays out no text never builds it.
pub fn set_shared_missing_glyph_protection(on: bool) {
    *WANT_GLYPH_PROTECTION.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(on);
    if uses_system_fonts() {
        warm_shared();
    }
    if let Some(engine) = shared_if_built() {
        apply_glyph_protection(engine);
    }
}

/// Starts building [`shared`] (the system font scan) on a background thread, so the Type tool's
/// font menus don't stall the UI when they first draw. Call once at startup; calling again does
/// nothing.
pub fn warm_shared() {
    let _ = try_shared();
}

mod warm {
    use std::sync::{Mutex, OnceLock, PoisonError};
    use std::thread::JoinHandle;

    /// A lazily built value whose (slow) construction can run on a background thread.
    pub(crate) struct Warm<T: 'static> {
        cell: OnceLock<T>,
        scan: Mutex<Option<JoinHandle<()>>>,
    }

    impl<T: Send + Sync + 'static> Warm<T> {
        pub(crate) const fn new() -> Self {
            Self { cell: OnceLock::new(), scan: Mutex::new(None) }
        }

        /// The value if it is built; starts nothing.
        pub(crate) fn get(&'static self) -> Option<&'static T> {
            self.cell.get()
        }

        /// The value, building it on this thread (or waiting for the background build).
        pub(crate) fn get_or_init(&'static self, init: fn() -> T) -> &'static T {
            self.cell.get_or_init(init)
        }

        /// The value if it is built. With `background`, the first call starts building it on a
        /// worker thread and returns `None` until that finishes; otherwise (or when no thread can
        /// be started, or the worker died) it is built here.
        pub(crate) fn try_get(&'static self, init: fn() -> T, background: bool) -> Option<&'static T> {
            if let Some(v) = self.cell.get() {
                return Some(v);
            }
            if !background {
                return Some(self.get_or_init(init));
            }
            let mut scan = self.scan.lock().unwrap_or_else(PoisonError::into_inner);
            match scan.as_ref() {
                Some(worker) if !worker.is_finished() => None,
                // Finished: the value is set, or the worker panicked and this thread retries.
                Some(_) => {
                    drop(scan);
                    Some(self.get_or_init(init))
                }
                None => match std::thread::Builder::new().name("photocraft-font-scan".into()).spawn(move || {
                    self.get_or_init(init);
                }) {
                    Ok(worker) => {
                        *scan = Some(worker);
                        self.cell.get()
                    }
                    Err(_) => {
                        drop(scan);
                        Some(self.get_or_init(init))
                    }
                },
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::Warm;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};

        static OPEN: AtomicBool = AtomicBool::new(false);

        /// A slow build: waits until the test opens the gate (at most 2 s).
        fn slow() -> u32 {
            let start = Instant::now();
            while !OPEN.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(1));
            }
            7
        }

        #[test]
        fn try_get_does_not_block_while_the_background_build_runs() {
            static W: Warm<u32> = Warm::new();
            let start = Instant::now();
            assert_eq!(W.try_get(slow, true), None, "the first call starts the build and returns at once");
            assert_eq!(W.try_get(slow, true), None, "still building");
            assert!(start.elapsed() < Duration::from_secs(1), "try_get blocked for {:?}", start.elapsed());
            OPEN.store(true, Ordering::SeqCst);
            let deadline = Instant::now() + Duration::from_secs(10);
            let v = loop {
                if let Some(v) = W.try_get(slow, true) {
                    break *v;
                }
                assert!(Instant::now() < deadline, "the background build never finished");
                std::thread::sleep(Duration::from_millis(1));
            };
            assert_eq!(v, 7);
            assert_eq!(W.get_or_init(slow), &7);
        }
    }
}

#[cfg(test)]
mod baseline_shift_caret_tests;
#[cfg(test)]
mod block_tests;
#[cfg(test)]
mod color_tests;
#[cfg(test)]
mod hanging_punctuation_tests;
#[cfg(test)]
mod hyphen_tests;
#[cfg(test)]
mod list_hanging_indent_tests;

#[cfg(test)]
mod hyphenation_limit_values_tests;
#[cfg(test)]
mod list_marker_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod type_box_tests;
#[cfg(test)]
mod vertical_hyphenation_tests;
#[cfg(test)]
mod vertical_tests;
#[cfg(test)]
mod warp_text_box_tests;
