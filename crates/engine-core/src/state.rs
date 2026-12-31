//! Session state the engine crates share: plain data held in [`Session`] fields, read by core's
//! pipeline or by more than one crate. The commands that use each type live in the module its
//! section names, which re-exports it.

use std::sync::{Arc, Mutex};

use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::vector::Path;
use photocraft_doc::{AlphaChannel, ColorIndicates, DocId, Document, LayerId, Pattern, SmartContentsId};
use photocraft_geom::Rect;
use photocraft_paint::StrokePoint;
use photocraft_paint::mixer::MixerState;
use photocraft_raster::Surface;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{EngineError, Result, Session};

// ---------------------------------------------------------------------------------------------
// File › Automate › Batch (`file_cmds`)

/// Input and successfully opened document identities of one Override Open scratch session.
pub(crate) struct BatchOpen {
    pub path: String,
    pub sources: Vec<photocraft_doc::DocId>,
    pub raw_ppi: f64,
    /// A recorded Open read a source that must not be replaced (Affinity, Krita, XCF, PDN).
    pub read_only: bool,
}

// ---------------------------------------------------------------------------------------------
// Clipboard (`edit_cmds`)

/// Pixels on the session clipboard, with where they came from (for Paste in Place).
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct Clip {
    /// Original SVG snapshot, when available. The raster mirror belongs to the same source.
    pub svg: Option<std::sync::Arc<Vec<u8>>>,
    /// Native colour indices for a multi-component clip, in channel order. Singletons are grayscale.
    pub components: Option<Vec<usize>>,
    pub surface: Surface,
    pub bounds: Rect,
    /// The copied layer itself, when Copy took a whole layer that Paste should recreate rather
    /// than rasterize (see [`whole_layer`](crate::edit_cmds::whole_layer)): a scratch document in the source's colour holding it.
    /// `surface` still holds its pixels, for Paste Into, masks, channels and other apps.
    pub layers: Option<Box<Document>>,
    /// The source document's resolution (ppi): File › New from the clipboard takes it, as
    /// Photoshop's Clipboard preset does. None for an image from another app.
    pub resolution: Option<f32>,
    /// The document the pixels were copied from: Paste keeps them in place only there, and
    /// centres them in any other (#8945). None for an image from another app.
    pub source: Option<DocId>,
    /// The artboard the pixels were copied from (its id and rect at the time), when they came
    /// from one: Paste into another board of the same document keeps their place on the board
    /// ([`board_shift`](crate::edit_cmds::board_shift), #8788). None outside boards, across several, or for a copied board.
    pub board: Option<(LayerId, Rect)>,
    /// The canvas the pixels were copied from: Paste in Place into a canvas of another size keeps
    /// their relative position (#29679). None from another app, a mask, a channel or a document
    /// with artboards.
    pub canvas: Option<Rect>,
}

// ---------------------------------------------------------------------------------------------
// Smart objects (`smart_cmds`)

/// One entry of [`Session::smart_origins`]: the document, the contents, the file they came from and the bytes it holds
/// for.
pub type SmartOrigin = (DocId, SmartContentsId, String, std::sync::Weak<Vec<u8>>);

/// An open Edit Contents document and the shared contents it updates when saved or closed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmartLink {
    /// Size decoded when the editor opened, for older links with no recorded dimensions.
    pub opened_size: photocraft_geom::Size,
    pub child: DocId,
    pub parent: DocId,
    pub layer: LayerId,
    pub contents_id: SmartContentsId,
    /// The source family restored when parent history undoes a projection commit.
    pub original_contents_id: SmartContentsId,
    /// The source projection edited by this child.
    pub pdf_import: Option<photocraft_doc::PdfImportOptions>,
}

impl SmartLink {
    /// Whether this editor owns a source projection or its materialized native family.
    pub fn matches(&self, parent: DocId, smart: &photocraft_doc::SmartObject) -> bool {
        let matches_projection = smart.pdf_selection() == self.pdf_import;
        let matches_native = self.contents_id != self.original_contents_id && smart.pdf_import.is_none();
        self.parent == parent
            && ((self.contents_id == smart.contents_id && (matches_projection || matches_native))
                || (self.original_contents_id == smart.contents_id && matches_projection))
    }
}

// ---------------------------------------------------------------------------------------------
// Quick Mask (`channel_cmds`)

/// Session-wide Quick Mask Options (double-click the Quick Mask button in Photoshop).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickMaskOptions {
    pub color: Color,
    pub opacity: f32,
    pub indicates: ColorIndicates,
}

impl Default for QuickMaskOptions {
    fn default() -> Self {
        Self { color: AlphaChannel::DEFAULT_COLOR, opacity: 0.5, indicates: ColorIndicates::MaskedAreas }
    }
}

// ---------------------------------------------------------------------------------------------
// Edit menu (`edit_menu_cmds`)

/// What Edit › Fade would fade: the result of the last filter, adjustment or paint command.
#[derive(Clone, Debug, PartialEq)]
pub struct FadeSource {
    pub doc: DocId,
    /// Document revision right after the command, or after a later step that only showed or hid
    /// other layers (#13805); any other change disables Fade.
    pub revision: u64,
    /// History id of the state before the command, which Fade blends back towards. Steps that only
    /// showed or hid other layers can sit between that state and the current one.
    pub before: Option<u64>,
    /// The document before the command, kept when no past row was left to name it (`before` is
    /// `None`, History States = 1): the step's own record still holds it right after the command.
    pub before_doc: Option<std::sync::Arc<Document>>,
    pub target: FadeTarget,
    pub label: String,
    /// History id of the faded step's own state: Fade is available again when an Undo of its Fade
    /// makes it current (#13804).
    pub op_state: Option<u64>,
    /// The Fade applied to this step: its history id and the document revision right after it.
    /// Fading again right after it replaces it (#13804).
    pub faded: Option<(u64, u64)>,
    /// The step changed the whole layer whatever was selected (Lens Correction and Adaptive Wide
    /// Angle on a pixel layer, with no set of colour channels targeted): Fade then blends without
    /// the selection's weight, which the step never had.
    pub ignored_selection: bool,
}

/// What the faded command changed, and so what Fade blends back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadeTarget {
    /// A layer's pixels.
    Pixels(LayerId),
    /// A layer's layer mask.
    Mask(LayerId),
    /// An alpha or spot channel (index into [`Document::channels`]).
    Channel(usize),
    /// The Quick Mask.
    QuickMask,
}

/// A custom shape (Edit › Define Custom Shape), usable by the Custom Shape tool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomShape {
    pub name: String,
    pub path: Path,
}

/// Remembered Find and Replace Text match (or collapsed cursor after a replacement) and the
/// search query it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindCursor {
    /// The document the match was found in: open documents can share layer ids (#19199).
    pub doc: DocId,
    pub layer: LayerId,
    pub start: usize,
    pub end: usize,
    pub find: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub ignore_accents: bool,
    pub forward: bool,
    pub all_layers: bool,
}

/// Layer selection that a Find Next over several selected layers narrowed to its match layer, the
/// document it was taken in, and that document's revision after Find's own last change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindSelection {
    pub doc: DocId,
    pub active: Option<LayerId>,
    pub selected: Vec<LayerId>,
    pub anchor: Option<LayerId>,
    pub revision: u64,
}

/// Edit-menu state kept by the session.
#[derive(Clone, Debug, Default)]
pub struct EditState {
    pub fade: Option<FadeSource>,
    /// Per document, whether its latest Lens Correction or Adaptive Wide Angle run was started with no set of colour
    /// channels targeted, as it was when it started: a background job commits later, the Channels view may have changed
    /// meanwhile, and another document can run the same commands in between. Each entry is read once, by Fade's
    /// bookkeeping of that document ([`FadeSource::ignored_selection`]).
    pub(crate) whole_layer_hints: Vec<(DocId, bool)>,
    /// Last Preserve Luminosity edit on a Photo Filter layer, for new layers in this session.
    pub photo_filter_preserve_luminosity: Option<bool>,
    /// Custom shape library (the vector tools read it).
    pub custom_shapes: Vec<CustomShape>,
    /// Find and Replace Text position and the query it belongs to.
    pub find_cursor: Option<FindCursor>,
    /// First layer visited in the current Find Next round (so wrapping stops before it). It
    /// belongs to `find_cursor`'s document and is dropped with the cursor.
    pub find_start: Option<LayerId>,
    /// Multi-selection a Find Next narrowed to its match layer, put back when the search ends.
    pub find_selection: Option<FindSelection>,
    /// Color Balance Preserve Luminosity last changed in layer Properties or a confirmed image adjustment.
    pub color_balance_preserve_luminosity: Option<bool>,
    /// The matrices `edit.transform` scales given in percent resolved to, for Transform Again
    /// (#28319): the journal keeps only the percentages, which name no fixed centre. Each with how
    /// many transforms the journal held before its own.
    pub(crate) percent_scales: Vec<(usize, [f64; 6])>,
}

// ---------------------------------------------------------------------------------------------
// Image › Analysis (`analysis_cmds`)

const COMMON: &[&str] = &["label", "dateTime", "document", "source", "scale", "scaleUnits", "scaleFactor"];
const SELECTION: &[&str] =
    &["count", "area", "perimeter", "circularity", "height", "width", "grayMin", "grayMax", "grayMean", "grayMedian", "integratedDensity", "histogram"];
const RULER: &[&str] = &["count", "length", "angle"];
const COUNT: &[&str] = &["count"];

/// The groups and their keys in the Select Data Points dialog. Count appears in all three source groups.
pub const DATA_POINT_GROUPS: [&[&str]; 4] = [COMMON, SELECTION, RULER, COUNT];

/// Data points a measurement source can offer.
pub fn available(source: &str) -> Vec<&'static str> {
    let extra = match source {
        "selection" => SELECTION,
        "ruler" => RULER,
        _ => COUNT,
    };
    COMMON.iter().chain(extra).copied().collect()
}

/// Image › Analysis › Select Data Points: one session-wide set, in Measurement Log column order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DataPoints {
    pub(crate) selected: Vec<String>,
}

impl Default for DataPoints {
    fn default() -> Self {
        Self { selected: crate::analysis_cmds::COLUMNS.iter().map(|&(key, _)| String::from(key)).collect() }
    }
}

impl DataPoints {
    /// Whether the named point is enabled for recording.
    pub fn contains(&self, key: &str) -> bool {
        self.selected.iter().any(|point| point == key)
    }

    /// Selected keys that are available for the given source.
    pub fn of(&self, source: &str) -> Vec<&'static str> {
        available(source).into_iter().filter(|key| self.contains(key)).collect()
    }

    pub(crate) fn is_shared(key: &str) -> bool {
        COMMON.contains(&key) || key == "count"
    }

    pub(crate) fn set(&mut self, key: &str, on: bool) {
        if on {
            if !self.contains(key) {
                self.selected.push(key.into());
            }
        } else {
            self.selected.retain(|point| point != key);
        }
    }
}

/// One Measurement Log row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LogRow {
    /// Unique in the session: a number in the first column can come again, an id does not.
    pub id: u64,
    /// The row number the log shows (#30792). It stays with the row and starts at 1 again once the log is empty.
    #[serde(default)]
    pub number: u64,
    /// Data point values by key (see [`COLUMNS`](crate::analysis_cmds::COLUMNS)).
    pub values: Map<String, Value>,
    /// Whether an RGB document was measured, whose histogram the text export writes to a file of its own (#30804).
    #[serde(skip)]
    pub rgb: bool,
}

/// Session-wide analysis state (`Session::analysis`).
#[derive(Clone, Debug, Default)]
pub struct AnalysisState {
    pub log: Vec<LogRow>,
    pub(crate) next_row: u64,
    /// The number of the last row recorded since the log was empty.
    pub(crate) last_number: u64,
    /// Independent per-source counters for "Measurement N", "Ruler N", and "Count N" labels.
    pub(crate) next_measurement: u64,
    pub(crate) next_ruler: u64,
    pub(crate) next_count: u64,
    pub data_points: DataPoints,
}

// ---------------------------------------------------------------------------------------------
// File menu (`automate_cmds`)

/// Session state of the File-menu commands (not saved, not history).
#[derive(Clone, Debug, Default)]
pub struct FileMenuState {
    /// Documents with View › Lock Slices on; [`Session::slices_locked`](crate::Session::slices_locked) reads the active one.
    pub(crate) slices_locked: craft_tracked::Tracked<Vec<DocId>>,
    /// Documents with File › Generate › Image Assets on.
    pub image_assets: craft_tracked::Tracked<Vec<DocId>>,
    /// File › Print settings used last (Print One Copy repeats them).
    pub last_print: Option<Value>,
    /// Save for Web settings used last.
    pub last_web: Option<Value>,
    /// Results of the most recent script event (for inspection), newest last, capped.
    pub event_log: Vec<Value>,
    /// Set while event scripts run, so their commands don't fire events recursively.
    pub firing: bool,
}

// ---------------------------------------------------------------------------------------------
// Colour channel restriction (`color_channels`)

/// A bounded, cheap-to-copy set of native colour components (never transparency).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorChannels(u64);

/// The colour channels the running command may change, on one layer.
#[derive(Clone, Copy, Debug)]
pub struct Restriction {
    pub colors: ColorChannels,
    pub layer: photocraft_doc::LayerId,
}

impl ColorChannels {
    pub fn contains(self, index: usize) -> bool {
        index < 64 && self.0 & (1u64.checked_shl(index as u32).unwrap_or(0)) != 0
    }
    pub fn indices(self) -> impl Iterator<Item = usize> {
        (0..64).filter(move |i| self.contains(*i))
    }
    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn from_indices(indices: impl IntoIterator<Item = usize>, count: usize) -> Result<Self> {
        let mut bits = 0;
        for i in indices {
            if i >= count || i >= 64 {
                return Err(EngineError::Other("colour channel index is out of range".into()));
            }
            bits |= 1u64.checked_shl(i as u32).unwrap_or(0);
        }
        if bits == 0 {
            return Err(EngineError::Other("select at least one colour channel".into()));
        }
        Ok(Self(bits))
    }
    pub fn params(self) -> Value {
        json!({"colors": self.indices().collect::<Vec<_>>()})
    }
}

// ---------------------------------------------------------------------------------------------
// Live strokes (`brush_cmds`)

/// A finished live stroke offered to its own commit (the paint crate's `offer_live_stroke` and
/// `offer_live_retouch`): when the committing command matches it (same command,
/// document revision, params, seed and points), it takes these pixels instead of rendering the
/// stroke again.
pub struct LiveCommit {
    /// Mixer load before and after the stroke; transient, never serialized into the journal.
    pub mixer: Option<(MixerState, MixerState)>,
    pub cmd: String,
    pub base: (photocraft_doc::DocId, u64),
    pub params: Value,
    /// The Brush's and Pencil's seed; the retouching tools have none.
    pub seed: Option<u64>,
    pub points: Vec<StrokePoint>,
    pub surface: Surface,
    pub bounds: Rect,
}

impl LiveCommit {
    /// The params that decide the pixels, without the points and seed (compared separately).
    fn settings(p: &Value) -> Value {
        let mut p = p.clone();
        if let Some(o) = p.as_object_mut() {
            o.remove("points");
            o.remove("seed");
        }
        p
    }

    /// Whether a commit of `cmd` with `p` and `pts` on the session's active document takes these pixels.
    pub fn matches(&self, s: &Session, cmd: &str, p: &Value, pts: &[StrokePoint]) -> bool {
        let base = s.active().map(|st| (st.doc.id, st.revision));
        self.cmd == cmd
            && base == Some(self.base)
            && p.get("seed").and_then(Value::as_u64) == self.seed
            && self.points.len() == pts.len()
            && self.points.iter().zip(pts).all(|(a, b)| Self::rendered_point(a) == Self::rendered_point(b))
            && Self::settings(p) == Self::settings(&self.params)
    }

    /// A point as the renderer reads it: an unknown rotation reading (`None`) counts as present
    /// when its angle is nonzero, so a point pushed live and the same point parsed from the
    /// commit's params match when they paint the same dab.
    fn rendered_point(p: &StrokePoint) -> StrokePoint {
        StrokePoint { rotation_present: Some(p.rotation_present.unwrap_or(p.rotation != 0.0)), ..*p }
    }
}

// ---------------------------------------------------------------------------------------------
// Pattern library (`pattern_cmds`)

/// The app-level pattern library (Window › Patterns).
#[derive(Clone, Debug)]
pub struct PatternLibrary {
    pub items: Vec<Pattern>,
    /// Bumped when a pattern's pixels are replaced under the same id (an imported `.pat` whose
    /// id is already in the library), which its id, name and size don't show.
    pub pixels_rev: u64,
    /// Saved patterns held as a small preview until used, by id: their full size. The preset
    /// store reads the pixels ([`full`](crate::pattern_cmds::full)); everything that paints goes through
    /// [`resolve`](crate::pattern_cmds::resolve).
    pub stored: std::collections::HashMap<String, (u32, u32)>,
}

impl Default for PatternLibrary {
    fn default() -> Self {
        PatternLibrary { items: builtin(), pixels_rev: 0, stored: Default::default() }
    }
}

impl PatternLibrary {
    /// Add `pat`, or replace the pattern with its id (marking the pixels changed).
    pub fn upsert(&mut self, pat: Pattern) {
        self.stored.remove(&pat.id);
        match self.items.iter_mut().find(|q| q.id == pat.id) {
            Some(q) => {
                *q = pat;
                self.pixels_rev += 1;
            }
            None => self.items.push(pat),
        }
    }

    /// [`upsert`](Self::upsert) each of `pats`, finding the ids through one index rather than a
    /// scan of the library per pattern (a `.pat` of many patterns made the import quadratic).
    pub fn upsert_all(&mut self, pats: impl IntoIterator<Item = Pattern>) {
        let mut by_id = std::collections::HashMap::with_capacity(self.items.len());
        for (i, pattern) in self.items.iter().enumerate() {
            // Sequential upsert replaces the first matching ID, even in a legacy library with duplicates.
            by_id.entry(pattern.id.clone()).or_insert(i);
        }
        for pat in pats {
            self.stored.remove(&pat.id);
            match by_id.get(&pat.id) {
                Some(&i) => {
                    self.items[i] = pat;
                    self.pixels_rev += 1;
                }
                None => {
                    by_id.insert(pat.id.clone(), self.items.len());
                    self.items.push(pat);
                }
            }
        }
    }
}

fn hash01(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65535.0
}

fn procedural(name: &str, w: u32, h: u32, f: impl Fn(u32, u32) -> [f32; 3]) -> Pattern {
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, false);
    let mut s = Surface::new(fmt);
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&f(x, y));
        }
    }
    // Quantise through the 8-bit surface so ids are stable.
    s.write_region(Rect::new(0, 0, w as i32, h as i32), &px);
    Pattern::new(name, s, w, h)
}

/// Built-in patterns: generated procedurally here (our own, CC0), so the library is never empty.
pub fn builtin() -> Vec<Pattern> {
    static BUILTIN: std::sync::OnceLock<Vec<Pattern>> = std::sync::OnceLock::new();
    BUILTIN.get_or_init(build_builtin).clone()
}

fn build_builtin() -> Vec<Pattern> {
    let g = |v: f32| [v, v, v];
    vec![
        procedural("Checkerboard", 16, 16, |x, y| g(if (x / 8 + y / 8) % 2 == 0 { 0.8 } else { 1.0 })),
        procedural("Diagonal Lines", 8, 8, |x, y| g(if (x + y) % 8 < 2 { 0.2 } else { 1.0 })),
        procedural("Dots", 12, 12, |x, y| {
            let (dx, dy) = (x as f32 + 0.5 - 6.0, y as f32 + 0.5 - 6.0);
            g(((dx * dx + dy * dy).sqrt() - 3.0).clamp(0.0, 1.0))
        }),
        procedural("Grid", 16, 16, |x, y| g(if x == 0 || y == 0 { 0.55 } else { 1.0 })),
        procedural("Bricks", 32, 16, |x, y| {
            let row = y / 8;
            let xo = (x + if row % 2 == 1 { 8 } else { 0 }) % 16;
            let mortar = y % 8 == 7 || xo == 15;
            let n = hash01(x, y, 7) * 0.08;
            if mortar { [0.78 + n, 0.76 + n, 0.72 + n] } else { [0.62 + n, 0.27 + n * 0.5, 0.2] }
        }),
        procedural("Weave", 16, 16, |x, y| {
            let over = ((x / 4) + (y / 4)) % 2 == 0;
            let t = if over { (y % 4) as f32 / 3.0 } else { (x % 4) as f32 / 3.0 };
            let v = 0.55 + 0.35 * (1.0 - (2.0 * t - 1.0).abs());
            [v, v * 0.92, v * 0.8]
        }),
        procedural("Paper Noise", 64, 64, |x, y| {
            // Two octaves of smoothed value noise (wraps at 64 px).
            let oct = |cell: u32, seed: u32| {
                let (cx, cy) = (x / cell, y / cell);
                let (fx, fy) = ((x % cell) as f32 / cell as f32, (y % cell) as f32 / cell as f32);
                let n = 64 / cell;
                let v = |i: u32, j: u32| hash01(i % n, j % n, seed);
                let s = |t: f32| t * t * (3.0 - 2.0 * t);
                let (sx, sy) = (s(fx), s(fy));
                let a = v(cx, cy) + (v(cx + 1, cy) - v(cx, cy)) * sx;
                let b = v(cx, cy + 1) + (v(cx + 1, cy + 1) - v(cx, cy + 1)) * sx;
                a + (b - a) * sy
            };
            g(0.78 + 0.14 * oct(8, 1) + 0.08 * oct(2, 2))
        }),
    ]
}

// ---------------------------------------------------------------------------------------------
// Linked smart object files (`link_watch`)

/// A file's size and modification time (nanoseconds since 1970).
pub type Stamp = (u64, u128);

/// Stamps of a document's linked files taken on a worker thread: (document id, [(stored path,
/// the file it resolved to, layer ids, stamp)]).
pub type LinkScan = Arc<Mutex<Option<(u64, Vec<(String, Option<std::path::PathBuf>, Vec<u64>, Option<Stamp>)>)>>>;

#[cfg(test)]
mod pattern_library_tests {
    use super::*;

    #[test]
    fn batch_upsert_replaces_the_same_duplicate_as_sequential_upsert() {
        let mut first = builtin().remove(0);
        first.name = "First".into();
        let mut duplicate = first.clone();
        duplicate.name = "Duplicate".into();
        let mut replacement = first.clone();
        replacement.name = "Replacement".into();
        let mut actual = PatternLibrary { items: vec![first, duplicate], pixels_rev: 0, stored: Default::default() };
        let mut expected = actual.clone();
        expected.upsert(replacement.clone());
        actual.upsert_all([replacement]);
        let names = |library: &PatternLibrary| library.items.iter().map(|pattern| pattern.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&actual), names(&expected));
        assert_eq!(actual.pixels_rev, expected.pixels_rev);
    }

    #[test]
    fn batch_upsert_of_a_repeated_id_ends_as_sequential_upserts_do() {
        let mut stored = builtin().remove(0);
        stored.name = "Stored preview".into();
        let versions: Vec<Pattern> = ["Import 1", "Import 2"]
            .into_iter()
            .map(|name| {
                let mut p = stored.clone();
                p.name = name.into();
                p
            })
            .collect();
        let library = PatternLibrary { items: vec![stored.clone()], pixels_rev: 0, stored: [(stored.id.clone(), (512, 512))].into() };
        let mut expected = library.clone();
        for p in versions.clone() {
            expected.upsert(p);
        }
        let mut actual = library.clone();
        actual.upsert_all(versions);
        assert_eq!(actual.items.iter().map(|p| &p.name).collect::<Vec<_>>(), ["Import 2"], "the last import of the id wins, in place");
        assert!(actual.pixels_rev > library.pixels_rev + 1, "each replacement marks the pixels changed");
        assert_eq!(actual.pixels_rev, expected.pixels_rev);
        assert!(!actual.stored.contains_key(&stored.id), "the stored preview is gone: the imported pixels are the pattern");
    }
}
