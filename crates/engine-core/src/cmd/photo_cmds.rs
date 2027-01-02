//! Computational-photography automation: File › Automate › Photomerge, Merge to HDR Pro and
//! Crop and Straighten Photos. The registration and blending code
//! ([`photocraft_algo::panorama`]) is shared with Edit › Auto-Align / Auto-Blend Layers
//! (`align_cmds`).
//!
//! Inputs are files (`"paths"`: an array or a folder) or, with `"useOpenDocuments": true`, the
//! open documents (Photoshop's *Add Open Files*). Each command creates new documents; the
//! sources are untouched.

use photocraft_algo::exif;
use photocraft_algo::hdr::{self, MergeOptions, ToneMethod};
use photocraft_algo::panorama::{self, AlignOptions, Alignment, Layout, Placement, RoiImage};
use photocraft_algo::scancrop;
use photocraft_algo::tone::{HdrCurvePoint, HdrToning};
use photocraft_algo::transform::{Homography, Interp, warp_surface};
use photocraft_algo::warp::{Fold, Outline, warp_mesh_surface_checked};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, LayerMask, Size};
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::{Surface, to_rgba};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::file_cmds::{file_name, flattened, flattened_checked, import, import_with_options, list_images, read_file, read_file_limited};
use crate::{EngineError, Result, Session};

/// The sources as Manually Set EV sees them before the merge (#14013).
pub mod hdr_sources;

/// Wall-clock timer for the `ms` fields of results (always 0 on the web, where
/// `std::time::Instant` is unavailable).
pub(crate) struct Stopwatch(#[cfg(not(target_arch = "wasm32"))] std::time::Instant);

impl Stopwatch {
    pub(crate) fn start() -> Self {
        Stopwatch(
            #[cfg(not(target_arch = "wasm32"))]
            std::time::Instant::now(),
        )
    }
    pub(crate) fn ms(&self) -> f64 {
        #[cfg(not(target_arch = "wasm32"))]
        return self.0.elapsed().as_secs_f64() * 1000.0;
        #[cfg(target_arch = "wasm32")]
        0.0
    }
}

/// Longest side used for feature registration.
pub(crate) const REGISTER_SIDE: usize = 1200;

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

// ---------- sources ----------

/// One input image, flattened.
pub(crate) struct Source {
    pub name: String,
    pub surf: Surface,
    pub w: usize,
    pub h: usize,
    pub exif: exif::CameraInfo,
    original_format: PixelFormat,
}

/// Loaded sources, the common pixel format and its ICC profile: the first source's, or the first
/// RGB source's when an 8-bit grayscale-first Photomerge is promoted to RGB.
type Loaded = (Vec<Source>, PixelFormat, Option<std::sync::Arc<Vec<u8>>>);

/// Pixel bytes every surface `doc` holds, counting a tile shared between surfaces once.
fn document_pixels(doc: &Document) -> usize {
    let mut seen = std::collections::HashSet::new();
    let mut total = 0usize;
    doc.for_each_surface(|surface| {
        for (_, tile) in surface.tiles() {
            if seen.insert(std::sync::Arc::as_ptr(tile) as usize) {
                total = total.saturating_add(tile.len());
            }
        }
    });
    total
}

/// Bytes a `w` × `h` surface allocates in `bpp`: whole 256 px tiles, as [`Surface`] stores them.
fn surface_bytes(w: usize, h: usize, bpp: usize) -> usize {
    if w == 0 || h == 0 {
        return 0;
    }
    let side = TILE_SIZE as usize;
    w.div_ceil(side).saturating_mul(h.div_ceil(side)).saturating_mul(side.saturating_mul(side)).saturating_mul(bpp)
}

/// Bytes the sources that could not be aligned keep allocated through the blend: whole tiles each, as [`Surface`] stores
/// them (CodeRabbit on #16071), so a 1 x 30000 source is charged its 118 tiles, not its 120,000 pixel bytes.
fn unplaced_source_bytes(sizes: impl Iterator<Item = (usize, usize)>, bpp: usize) -> usize {
    sizes.fold(0usize, |n, (w, h)| n.saturating_add(surface_bytes(w, h, bpp)))
}

/// `bytes` for people ("12 MiB", "900 KiB", "17 B").
fn bytes_text(bytes: usize) -> String {
    if bytes >= 1 << 20 {
        format!("{} MiB", bytes >> 20)
    } else if bytes >= 1 << 10 {
        format!("{} KiB", bytes >> 10)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod photomerge_mixed_mode_tests;
#[cfg(test)]
mod photomerge_whole_pixel_tests;

/// Keeps a Photomerge's sources inside the command's memory budget while they are loaded.
///
/// `None` (Merge to HDR Pro) has no budget and loads as before. With a budget, a file is read
/// only up to what is left, its import is lowered to that remainder through the importer's own
/// preflight, and the decoded document plus the surfaces flattening allocates are charged
/// before the source is flattened.
struct SourceLoad {
    budget: Option<usize>,
    /// Pixels of the flattened sources kept so far.
    retained: usize,
    /// Sources admitted so far (for the error message).
    count: usize,
}

impl SourceLoad {
    fn new(budget: Option<usize>) -> Self {
        Self { budget, retained: 0, count: 0 }
    }

    /// What one more source needs while it is flattened: the document's own pixels, the source
    /// surface, the flatten's working and output surfaces, and a file's encoded bytes.
    fn needed(&self, doc: &Document, bpp: usize, encoded: usize) -> usize {
        let b = doc.bounds();
        let output = surface_bytes(b.width() as usize, b.height() as usize, bpp);
        self.retained.saturating_add(encoded).saturating_add(document_pixels(doc)).saturating_add(output.saturating_mul(2))
    }

    fn exceeds(&self, cmd: &str, doc: &Document, bpp: usize, encoded: usize, budget: usize) -> EngineError {
        let b = doc.bounds();
        crate::allocation::error(
            cmd,
            &format!(
                "loading {} source image(s) plus another {}×{} one needs about {}, which exceeds the {} budget; use fewer or smaller images, or raise \"memoryBudget\"",
                self.count,
                b.width(),
                b.height(),
                bytes_text(self.needed(doc, bpp, encoded)),
                bytes_text(budget)
            ),
        )
    }

    /// Admits and charges one `doc` flattened in `bpp`, or fails before the flatten allocates.
    fn admit(&mut self, cmd: &str, doc: &Document, bpp: usize, encoded: usize) -> Result<()> {
        let Some(budget) = self.budget else {
            self.count += 1;
            return Ok(());
        };
        if self.needed(doc, bpp, encoded) > budget {
            return Err(self.exceeds(cmd, doc, bpp, encoded, budget));
        }
        let b = doc.bounds();
        self.retained = self.retained.saturating_add(surface_bytes(b.width() as usize, b.height() as usize, bpp));
        self.count += 1;
        Ok(())
    }

    /// What is left of the budget for the next source.
    fn remaining(&self, cmd: &str) -> Result<usize> {
        let Some(budget) = self.budget else { return Ok(usize::MAX) };
        budget
            .checked_sub(self.retained)
            .filter(|left| *left > 0)
            .ok_or_else(|| crate::allocation::error(cmd, &format!("the sources loaded so far use the whole {} budget", bytes_text(budget))))
    }

    /// Reads and imports one file, bounding the encoded read and the decode by what is left.
    /// `None` (Merge to HDR Pro) reads and imports as before.
    fn load_file(&mut self, s: &Session, path: &str, cmd: &str) -> Result<(String, Document, usize)> {
        let name = file_name(path);
        if self.budget.is_none() {
            let bytes = read_file(path)?;
            return Ok((name.clone(), import(&name, &bytes)?, bytes.len()));
        }
        let left = self.remaining(cmd)?;
        let bytes = read_file_limited(path, u64::try_from(left).unwrap_or(u64::MAX)).map_err(|e| match e.kind() {
            // Only a file over what is left, or one memory cannot hold, is a memory error; a
            // missing or unreadable file is a file error, as without a budget.
            std::io::ErrorKind::FileTooLarge | std::io::ErrorKind::OutOfMemory => {
                crate::allocation::error(cmd, &format!("{e} (only {} is left of the budget for a source file's bytes)", bytes_text(left)))
            }
            _ => EngineError::Other(format!("{path}: {e}")),
        })?;
        let available = left.saturating_sub(bytes.len());
        let opts = self.import_options(s, &name, &bytes, available, cmd)?;
        let doc = import_with_options(&name, &bytes, &opts).map_err(|e| match e {
            // The caller limit is this command's remainder, not the machine's hard limit.
            EngineError::PsdHardBudget { required, limit, .. } if limit == u64::try_from(available).unwrap_or(u64::MAX) => crate::allocation::error(
                cmd,
                &format!(
                    "decoding {name} needs about {}, which exceeds the {} left; use fewer or smaller images, or raise \"memoryBudget\"",
                    bytes_text(usize::try_from(required).unwrap_or(usize::MAX)),
                    bytes_text(available)
                ),
            ),
            e => e,
        })?;
        Ok((name, doc, bytes.len()))
    }

    /// The importer options that lower this import to what is left after the retained sources
    /// and the encoded buffer: the importer's own PSD/TIFF preflight, or a flat decode limit.
    /// The decoded document and the flatten are still charged by [`Self::admit`].
    fn import_options(&self, s: &Session, name: &str, bytes: &[u8], available: usize, cmd: &str) -> Result<photocraft_io::ImportOptions> {
        use photocraft_io::ImportPreflight;
        let mut opts = crate::jobs::import_options(s.prefs());
        // Photomerge loads its files upright, as Merge to HDR Pro does without a budget (#25913).
        opts.ignore_rotation = false;
        if available == 0 {
            return Err(crate::allocation::error(
                cmd,
                &format!("the sources already loaded and {name}'s {} encoded bytes use the whole budget", bytes_text(bytes.len())),
            ));
        }
        let limit = u64::try_from(available).unwrap_or(u64::MAX);
        match photocraft_io::import_preflight(name, bytes) {
            ImportPreflight::Psd => opts.psd_max_pixel_bytes = limit,
            ImportPreflight::Tiff => {
                self.admit_tiff_header(name, bytes, available, cmd)?;
                opts.psd_max_pixel_bytes = limit;
            }
            ImportPreflight::Flat => {
                // The decoded buffer, the document built from it and the flatten's output are
                // alive together, so keep a third of the remainder for each.
                let decode = available / 3;
                if decode == 0 {
                    return Err(crate::allocation::error(
                        cmd,
                        &format!("no room is left to decode {name} after the {} of sources already loaded", bytes_text(self.retained)),
                    ));
                }
                opts.flat_max_pixel_bytes = u64::try_from(decode).unwrap_or(u64::MAX);
            }
            ImportPreflight::Unbounded => {
                return Err(bad(
                    cmd,
                    format!(
                        "{name}: this format has no memory estimate before decoding, so Photomerge cannot fit it into its budget; use a PSD, TIFF or flat raster file, or open it first and add the open document"
                    ),
                ));
            }
        }
        Ok(opts)
    }

    /// Refuses a TIFF whose default page alone would not fit in `available`; a layered TIFF is
    /// also bounded by the importer's own PSD-style preflight.
    fn admit_tiff_header(&self, name: &str, bytes: &[u8], available: usize, cmd: &str) -> Result<()> {
        let info = photocraft_codecs::tiff_info(bytes).map_err(|e| bad(cmd, format!("{name}: {e}")))?;
        let page = info.default_page().and_then(|i| info.pages.get(i)).ok_or_else(|| bad(cmd, format!("{name}: the TIFF has no readable page")))?;
        let bpp = u64::from(page.samples_per_pixel).saturating_mul(u64::from(page.bits_per_sample).div_ceil(8));
        let needed = u64::from(page.width).saturating_mul(u64::from(page.height)).saturating_mul(bpp);
        let available = u64::try_from(available).unwrap_or(u64::MAX);
        if needed > available {
            let needed = usize::try_from(needed).unwrap_or(usize::MAX);
            let available = usize::try_from(available).unwrap_or(usize::MAX);
            return Err(crate::allocation::error(
                cmd,
                &format!(
                    "{name} needs about {} for its {}×{} page, which exceeds the {} left",
                    bytes_text(needed),
                    page.width,
                    page.height,
                    bytes_text(available)
                ),
            ));
        }
        Ok(())
    }
}

/// A lower bound on retained tiles for an all-RGB JPEG sweep. Leave other inputs to the importer.
#[cfg(not(target_arch = "wasm32"))]
fn jpeg_source_tile_bytes(paths: &[String], budget: usize) -> Option<usize> {
    use std::io::Read as _;

    // Give the pinned parser a bounded prefix. Large metadata or an inconclusive header
    // falls back to the ordinary import and its existing budget checks.
    const MAX_HEADER_BYTES: usize = 64 << 10;
    let mut header = Vec::new();
    paths.iter().try_fold(0usize, |total, name| {
        let path = std::path::Path::new(name);
        if !path.is_file() {
            return None;
        }
        header.clear();
        std::fs::File::open(path).ok()?.take(budget.min(MAX_HEADER_BYTES) as u64).read_to_end(&mut header).ok()?;
        if photocraft_formats::detect(&file_name(name), &header) != Some(photocraft_formats::Format::Jpeg) {
            return None;
        }
        let info = photocraft_codecs::jpeg_info(&header)?;
        if info.layout != photocraft_codecs::ChannelLayout::Rgb || info.width == 0 || info.height == 0 {
            return None;
        }
        // The importer retains at least four bytes per pixel for RGB plus alpha. Swapping
        // width and height for EXIF orientation cannot change the tile count.
        Some(total.saturating_add(surface_bytes(info.width as usize, info.height as usize, 4)))
    })
}

/// Sources collected so far, with the first source's format and ICC profile. `load_sources`
/// replaces both with RGBA8 and the first RGB source's profile when an 8-bit grayscale-first
/// Photomerge also holds an RGB source.
#[derive(Default)]
struct Sources {
    out: Vec<Source>,
    fmt: Option<PixelFormat>,
    icc: Option<std::sync::Arc<Vec<u8>>>,
    // A grayscale-first 8-bit Photomerge may become RGB. Keep any RGB source in
    // colour until we know whether all sources are in the supported combination.
    gray_first: bool,
    has_rgb: bool,
    rgb_icc: Option<std::sync::Arc<Vec<u8>>>,
}

impl Sources {
    /// Flattens `d`, admitted by `load` first, into the common format. In a grayscale-first
    /// Photomerge an RGB source is flattened to RGBA8 while the common format is still gray;
    /// `load_sources` converts the sources to the final format at its end.
    fn add(&mut self, load: &mut SourceLoad, name: String, d: &Document, encoded: usize, cmd: &str) -> Result<()> {
        let source_fmt = d.pixel_format();
        // These modes need an RGB intermediate for registration and blending.
        let mut output_fmt = *self.fmt.get_or_insert_with(|| {
            self.gray_first = cmd == "file.automate.photomerge" && source_fmt.mode == ColorMode::Grayscale && source_fmt.sample == SampleType::U8;
            if matches!(source_fmt.mode, ColorMode::Cmyk | ColorMode::Lab | ColorMode::Multichannel) {
                PixelFormat::new(ColorMode::Rgb, source_fmt.sample, true)
            } else {
                source_fmt
            }
        });
        if self.out.is_empty() && source_fmt.mode == output_fmt.mode {
            self.icc = d.icc_profile.clone();
        }
        if source_fmt.sample != SampleType::U8 || !matches!(source_fmt.mode, ColorMode::Grayscale | ColorMode::Rgb) {
            self.gray_first = false;
        }
        if self.gray_first && source_fmt.mode == ColorMode::Rgb {
            output_fmt = PixelFormat::RGBA8;
            if !self.has_rgb {
                self.has_rgb = true;
                self.rgb_icc = d.icc_profile.clone();
            }
        }
        let info = d.metadata.exif.as_ref().map(|e| exif::read(e)).unwrap_or_default();
        load.admit(cmd, d, output_fmt.bytes_per_pixel(), encoded)?;
        self.out.push(Source {
            name,
            surf: flattened_checked(d, output_fmt, cmd)?,
            w: d.size.width as usize,
            h: d.size.height as usize,
            exif: info,
            original_format: source_fmt,
        });
        Ok(())
    }
}

/// Whether Photomerge or Merge to HDR Pro takes the session's open documents as inputs.
pub fn uses_open_documents(p: &Value) -> bool {
    p.get("useOpenDocuments").and_then(Value::as_bool).unwrap_or(false)
}

/// Resolve the file inputs used by Photomerge and Merge to HDR Pro.
pub fn input_files(p: &Value) -> Result<Vec<String>> {
    // "Use open documents" ignores the dialog's prefilled folder (#13580).
    // An explicit file list still adds to the open documents.
    match p.get("paths").or_else(|| p.get("input")).filter(|v| !(uses_open_documents(p) && v.is_string())) {
        Some(Value::Array(a)) => Ok(a.iter().filter_map(Value::as_str).map(str::to_string).collect()),
        Some(Value::String(dir)) => list_images(dir),
        _ => Ok(Vec::new()),
    }
}

/// Flattens the open documents and files named by `p` into common-format sources. With a
/// `budget`, each source is read, imported and admitted by [`SourceLoad`]; `None` (Merge to HDR
/// Pro) only flattens, as before. `cmd` names the command in errors.
fn load_sources(s: &Session, p: &Value, cmd: &str, budget: Option<usize>) -> Result<Loaded> {
    let mut src = Sources::default();
    let mut load = SourceLoad::new(budget);
    if uses_open_documents(p) {
        for d in s.documents() {
            src.add(&mut load, d.doc.name.clone(), &d.doc, 0, cmd)?;
        }
    }
    let paths = input_files(p)?;
    #[cfg(not(target_arch = "wasm32"))]
    if src.out.is_empty()
        && paths.len() >= 2
        && let Some(budget) = budget
        && let Some(minimum) = jpeg_source_tile_bytes(&paths, budget)
        && minimum > budget
    {
        return Err(crate::allocation::error(
            cmd,
            &format!(
                "{} JPEG sources need at least {} of retained pixels, which exceeds the {} budget before decoding; use fewer or smaller images, or raise \"memoryBudget\"",
                paths.len(),
                bytes_text(minimum),
                bytes_text(budget),
            ),
        ));
    }
    for path in &paths {
        let (name, doc, encoded) = load.load_file(s, path, cmd)?;
        src.add(&mut load, name, &doc, encoded, cmd)?;
    }
    if src.out.is_empty() {
        return Err(bad(cmd, "pass \"paths\" (files or a folder) or \"useOpenDocuments\": true"));
    }
    let Some(mut fmt) = src.fmt else { return Err(bad(cmd, "no readable image sources")) };
    if src.gray_first && src.has_rgb {
        fmt = PixelFormat::RGBA8;
        src.icc = src.rgb_icc;
    }
    for image in &mut src.out {
        let old = image.surf.format();
        if old == fmt {
            continue;
        }
        // Both surfaces are live while a source is converted. Charge the larger
        // final format as well as this transient peak before allocating tiles.
        let bytes = surface_bytes(image.w, image.h, fmt.bytes_per_pixel());
        if bytes > load.remaining(cmd)? {
            return Err(crate::allocation::error(cmd, &format!("converting {} needs another {} for its pixels", image.name, bytes_text(bytes))));
        }
        image.surf = image.surf.try_convert(fmt)?;
        load.retained = load.retained.saturating_sub(surface_bytes(image.w, image.h, old.bytes_per_pixel())).saturating_add(bytes);
    }
    Ok((src.out, fmt, src.icc))
}

/// Luminance and coverage of `surf` over `area`, box-downsampled by `k`.
pub(crate) fn luma_alpha(surf: &Surface, area: Rect, k: usize) -> (usize, usize, Vec<f32>, Vec<f32>) {
    registration_plane(surf, area, k, |[r, g, b]| 0.2126 * r + 0.7152 * g + 0.0722 * b)
}

fn registration_plane(surf: &Surface, area: Rect, k: usize, luminance: impl Fn([f32; 3]) -> f32) -> (usize, usize, Vec<f32>, Vec<f32>) {
    let fmt = surf.format();
    let n = fmt.channels();
    let (w, h) = (area.width() as usize, area.height() as usize);
    let (sw, sh) = (w.div_ceil(k).max(1), h.div_ceil(k).max(1));
    let (mut l, mut a, mut cnt) = (vec![0.0f32; sw * sh], vec![0.0f32; sw * sh], vec![0.0f32; sw * sh]);
    // Row by row keeps memory small for large images.
    for y in 0..h {
        let row = surf.read_region(Rect::new(area.x0, area.y0 + y as i32, area.x1, area.y0 + y as i32 + 1));
        for x in 0..w {
            let Some(px) = row.get(x * n..(x + 1) * n) else { break };
            let p = to_rgba(&fmt, px);
            let i = (y / k) * sw + x / k;
            l[i] += luminance([p[0], p[1], p[2]]) * p[3];
            a[i] += p[3];
            cnt[i] += 1.0;
        }
    }
    for i in 0..sw * sh {
        let c = cnt[i].max(1.0);
        l[i] = if a[i] > 0.0 { l[i] / a[i] } else { 0.0 };
        a[i] /= c;
    }
    (sw, sh, l, a)
}

/// Registers `images` (surface, content area) and returns full-resolution placements.
/// `focal35` is the 35 mm-equivalent focal length when known (EXIF).
pub fn register(images: &[(&Surface, Rect)], layout: Layout, reference: Option<usize>, geometric: bool, focal35: Option<f64>) -> Option<Alignment> {
    register_features(images, AlignOptions { layout, reference, geometric, focal: None }, focal35, TranslationCheck::Off)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TranslationCheck {
    Off,
    StandardLuma,
    GrayscaleLuma,
}

/// Shared body of [`register`]. The whole-pixel translation check (`translation_check`) runs
/// only when no source's longest side exceeds [`REGISTER_SIDE`] (1,200 px, so the downsampling
/// factor is 1); larger sources keep the existing `panorama::align` fit.
fn register_features(images: &[(&Surface, Rect)], mut opts: AlignOptions, focal35: Option<f64>, translation_check: TranslationCheck) -> Option<Alignment> {
    let side = images.iter().map(|(_, r)| r.width().max(r.height()) as usize).max().unwrap_or(1);
    let k = side.div_ceil(REGISTER_SIDE).max(1);
    opts.focal = focal35.map(|f| f / 36.0 * side as f64 / k as f64);
    let prepare = |mixed_gray: bool| -> Vec<panorama::PreparedImage> {
        images
            .iter()
            .map(|(s, r)| {
                let (w, h, l, a) = if mixed_gray {
                    // Use the same luma weights and quantization as converting an RGB tile to Gray.
                    registration_plane(s, *r, k, |rgb| (photocraft_color::convert::rgb_to_gray(rgb) * 255.0).round() / 255.0)
                } else {
                    luma_alpha(s, *r, k)
                };
                let valid = a.iter().any(|v| *v < 0.5).then(|| a.iter().map(|v| *v > 0.5).collect());
                (w, h, l, valid)
            })
            .collect()
    };
    let features = |prepared: &[panorama::PreparedImage]| {
        let feats = panorama::detect_many(prepared, 800);
        let matches = panorama::match_pairs(&feats);
        (feats, matches)
    };
    let a = if translation_check == TranslationCheck::GrayscaleLuma && k == 1 {
        let gray = prepare(true);
        let (feats, matches) = features(&gray);
        panorama::align_translated_crops(&gray, &feats, &matches, &opts)
    } else {
        None
    }
    .or_else(|| {
        let prepared = prepare(false);
        let (feats, matches) = features(&prepared);
        if translation_check == TranslationCheck::StandardLuma
            && k == 1
            && let Some(a) = panorama::align_translated_crops(&prepared, &feats, &matches, &opts)
        {
            return Some(a);
        }
        panorama::align(&feats, &matches, &opts)
    })?;
    let kf = k as f64;
    Some(Alignment { placements: a.placements.iter().map(|p| p.as_ref().map(|p| p.scaled(kf))).collect(), focal: a.focal * kf, rms: a.rms * kf, ..a })
}

/// The intensity registration searches planes at most this many pixels across: the pose is
/// resolution independent, so the fit still applies at full resolution.
pub(crate) const DIRECT_SIDE: usize = 2048;

/// A layer and its neighbour must share at least this fraction of the plane at the pose found.
const DIRECT_MIN_OVERLAP: f64 = 0.25;
/// The reference and the warped layer must correlate at least this much: a bracket of one scene
/// correlates near 1 whatever the exposure; unrelated pictures, or a pose that ran into the
/// search box, do not.
const DIRECT_MIN_CORRELATION: f64 = 0.5;

/// The error of either registration when the layers have no detail in common.
pub const NO_DETAIL: &str = "Auto-Align couldn't find enough matching detail between the layers";

/// Registers `images` (surface, content area, all of one size) by intensity
/// ([`photocraft_algo::direct`]), for layers that nearly coincide (a focus or exposure bracket,
/// a burst): outward from the reference, each layer to the previous one aligned, starting from
/// its pose. The luminance planes are built at the search scale (≤ [`DIRECT_SIDE`] across), so
/// nothing full-resolution is held or warped. A layer whose best pose overlaps its neighbour
/// too little or explains too little of it is no fit, and fails with [`NO_DETAIL`]. Planar
/// layouts only; Auto means a similarity (Collage).
pub fn register_direct(images: &[(&Surface, Rect)], layout: Layout, reference: usize) -> std::result::Result<Alignment, String> {
    use photocraft_algo::direct::{self, Plane, Pose};
    use photocraft_algo::transform::Homography;
    let (motion, layout) = match layout {
        Layout::Reposition => (panorama::Motion::Translation, Layout::Reposition),
        Layout::Auto | Layout::Collage => (panorama::Motion::Similarity, Layout::Collage),
        Layout::Perspective => (panorama::Motion::Homography, Layout::Perspective),
        Layout::Cylindrical | Layout::Spherical => {
            return Err("the intensity registration supports the auto, perspective, collage and reposition projections".into());
        }
    };
    let n = images.len();
    let Some(&(_, area)) = images.get(reference) else { return Err("no layers to align".into()) };
    let (fw, fh) = (area.width().max(1) as usize, area.height().max(1) as usize);
    if images.iter().any(|(_, r)| (r.width(), r.height()) != (area.width(), area.height())) {
        return Err("the layers to align have different sizes".into());
    }
    // Luminance at the search scale: the box average over k×k pixels, read row by row.
    let k = fw.max(fh).div_ceil(DIRECT_SIDE).max(1);
    let planes: Vec<(Vec<f32>, Option<Vec<bool>>)> = images
        .iter()
        .map(|(s, r)| {
            let (_, _, l, a) = luma_alpha(s, *r, k);
            let valid = a.iter().any(|v| *v < 0.5).then(|| a.iter().map(|v| *v > 0.5).collect());
            (l, valid)
        })
        .collect();
    let (w, h) = (fw.div_ceil(k).max(1), fh.div_ceil(k).max(1));
    let min_overlap = (DIRECT_MIN_OVERLAP * (w * h) as f64) as usize;
    let mut poses: Vec<Option<Pose>> = vec![None; n];
    let mut rmss = Vec::new();
    let mut pairs = Vec::new();
    for dir in [1i64, -1] {
        let Some((ref_luma, ref_valid)) = planes.get(reference) else { continue };
        let (mut prev_luma, mut prev_valid) = (ref_luma.clone(), ref_valid.clone());
        let mut init = Pose::IDENTITY;
        let mut i = reference as i64 + dir;
        while i >= 0 && (i as usize) < n {
            let idx = i as usize;
            let Some((l, v)) = planes.get(idx) else { break };
            let target = Plane { w, h, luma: l, valid: v.as_deref() };
            let reg = direct::register(&Plane { w, h, luma: &prev_luma, valid: prev_valid.as_deref() }, &target, motion, init, 0);
            if reg.overlap < min_overlap || reg.correlation < DIRECT_MIN_CORRELATION {
                return Err(NO_DETAIL.into());
            }
            init = reg.pose;
            (prev_luma, prev_valid) = {
                let (wl, wv) = direct::warp(&target, &reg.pose);
                (wl, Some(wv))
            };
            pairs.push(((i - dir) as usize, idx, reg.overlap * k * k));
            rmss.push(reg.rms);
            poses[idx] = Some(reg.pose);
            i += dir;
        }
    }
    let center = [fw as f64 / 2.0, fh as f64 / 2.0];
    let to_center = Homography([1.0, 0.0, center[0], 0.0, 1.0, center[1], 0.0, 0.0, 1.0]);
    let placement = |hm: &Homography| Placement { projection: panorama::Projection::Plane, focal: fw.max(fh) as f64, center, k1: 0.0, h: hm.mul(&to_center) };
    // The pose is in fractions of the layer: its matrix at full resolution places the layer.
    let placements: Vec<Option<Placement>> =
        (0..n).map(|i| if i == reference { Some(placement(&Homography::IDENTITY)) } else { poses[i].map(|p| placement(&p.matrix(fw, fh))) }).collect();
    let rms = if rmss.is_empty() { 0.0 } else { rmss.iter().sum::<f64>() / rmss.len() as f64 };
    Ok(Alignment { layout, reference, placements, focal: 0.0, k1: 0.0, pairs, rms })
}

/// The 35 mm focal length agreed by the sources' EXIF (median), if any.
fn exif_focal(srcs: &[Source]) -> Option<f64> {
    let mut f: Vec<f64> = srcs.iter().filter_map(|s| s.exif.focal_length_35mm).collect();
    f.sort_by(f64::total_cmp);
    f.get(f.len() / 2).copied()
}

/// Warps the content of `surf` inside `rect` by a placement shifted by `offset`; image
/// coordinates are surface coordinates minus `origin`.
pub fn warp_placed(surf: &Surface, rect: Rect, origin: (f64, f64), pl: &Placement, offset: (f64, f64), interp: Interp) -> Result<Surface> {
    let pl = pl.translated(offset.0, offset.1);
    if let Some(h) = plane_matrix(&pl, origin) {
        return Ok(warp_surface(surf, rect, &h, interp)?);
    }
    warp_mesh_surface_checked(
        surf,
        rect,
        &|x, y| pl.forward(x - origin.0, y - origin.1),
        Fold::Rows,
        interp,
        Outline::Antialiased,
        &photocraft_raster::Interrupt::NONE,
    )?
    .ok_or(EngineError::Cancelled)
}

/// The projective matrix of a planar, distortion-free placement (surface px → panorama px).
pub fn plane_matrix(pl: &Placement, origin: (f64, f64)) -> Option<Homography> {
    (pl.projection == panorama::Projection::Plane && pl.k1 == 0.0).then(|| {
        let t = Homography([1.0, 0.0, -pl.center[0] - origin.0, 0.0, 1.0, -pl.center[1] - origin.1, 0.0, 0.0, 1.0]);
        pl.h.mul(&t)
    })
}

/// What the blend may spend on bands: the budget less what its fixed buffers use (`fixed_during_bands`) and less the
/// sources that could not be aligned, which stay allocated as layers of their own while it runs (#14095).
fn blend_band_budget(budget: usize, fixed_during_bands: usize, unplaced_bytes: usize) -> usize {
    budget.saturating_sub(fixed_during_bands).saturating_sub(unplaced_bytes)
}

/// Photomerge's working-memory budget in bytes, from [`budget_from`]: the `memoryBudget` param,
/// else `PHOTOCRAFT_PHOTOMERGE_BUDGET_MB`, else half of physical memory bounded by the available
/// RAM on Linux. The shared detector includes the process's memory cgroup.
fn photomerge_memory_budget(p: &Value) -> usize {
    let env_mb = std::env::var("PHOTOCRAFT_PHOTOMERGE_BUDGET_MB").ok();
    budget_from(p.get("memoryBudget").and_then(Value::as_u64), env_mb.as_deref(), crate::memory::physical_memory(), || {
        if cfg!(target_os = "linux") { photocraft_raster::memory::system::current().available_ram } else { None }
    })
}

/// Explicit limits take precedence. Cap the automatic allowance after applying the usual RAM
/// floor, so a small or exhausted container cannot be given a budget larger than its headroom.
fn budget_from(param: Option<u64>, env_mb: Option<&str>, ram: Option<u64>, available_ram: impl FnOnce() -> Option<u64>) -> usize {
    if let Some(b) = param {
        return usize::try_from(b).unwrap_or(usize::MAX);
    }
    if let Some(mb) = env_mb.and_then(|v| v.trim().parse::<u64>().ok()) {
        return usize::try_from(mb.saturating_mul(1 << 20)).unwrap_or(usize::MAX);
    }
    let default = (ram.unwrap_or(4 << 30) / 2).max(1 << 30);
    let budget = available_ram().map_or(default, |available| default.min(available.saturating_sub(photocraft_io::memory::RESERVE)));
    usize::try_from(budget).unwrap_or(usize::MAX)
}

/// Estimated peak working memory of a Photomerge and the part of it that stays allocated while
/// bands are built (the ROIs, weights and accumulators; what is left of the budget goes to the
/// bands, see [`panorama::band_bytes_bound`]). `source_sizes` and `placed_sizes` are the source
/// and warped sizes of the placed images, `cw` × `ch` the canvas, `cc` its colour channels and
/// `bpp` its bytes per pixel.
///
/// The peak is the largest of the phases, since each frees what the next no longer needs: warping
/// (sources and warped images), ROI conversion (ROIs, weights, warped images), the bands (ROIs,
/// accumulators and the largest band), the collapse (ROIs, accumulators and the running result),
/// the output (ROIs, blended colour, composite and output layers) and the fill (layers, composite
/// and the fill's own planes).
#[allow(clippy::too_many_arguments)]
fn estimate_photomerge_memory(
    source_sizes: &[(usize, usize)],
    placed_sizes: &[(usize, usize)],
    cw: usize,
    ch: usize,
    cc: usize,
    bpp: usize,
    blend: bool,
    fill: bool,
) -> (usize, usize) {
    let px_sum = |sizes: &[(usize, usize)]| sizes.iter().map(|&(w, h)| w.saturating_mul(h)).fold(0usize, usize::saturating_add);
    let sources = px_sum(source_sizes).saturating_mul(bpp);
    let roi_px = px_sum(placed_sizes);
    let warped = roi_px.saturating_mul(bpp);
    if !blend {
        return (sources.saturating_add(warped).max(warped), 0);
    }
    // ROI colours, alpha and the seam weights (f32 each).
    let rois_weights = roi_px.saturating_mul((cc + 2) * 4);
    let canvas_px = cw.saturating_mul(ch);
    // The accumulator and weight-sum pyramids (4/3 of a plane each).
    let accumulators = canvas_px.saturating_mul((cc + 1) * 4 * 4 / 3);
    let blend_out = canvas_px.saturating_mul((cc + 1) * 4);
    let output_layers = roi_px.saturating_mul(bpp + 1);
    let composite = canvas_px.saturating_mul(bpp);
    let fill_bytes = if fill { composite.saturating_add(24 << 20) } else { 0 };

    // The levels `seam_blend` blends with.
    let levels = panorama::blend_levels(cw, ch).min(7);
    let max_band_cost = placed_sizes.iter().map(|&(w, h)| panorama::band_bytes_bound(w, h, cc, levels, cw, ch)).max().unwrap_or(0);

    let fixed_during_bands = rois_weights.saturating_add(accumulators);
    let phases = [
        sources.saturating_add(warped),
        rois_weights.saturating_add(warped),
        fixed_during_bands.saturating_add(max_band_cost),
        fixed_during_bands.saturating_add(canvas_px.saturating_mul(cc * 4)),
        rois_weights.saturating_add(blend_out).saturating_add(composite).saturating_add(output_layers),
        output_layers.saturating_add(composite).saturating_add(fill_bytes),
    ];
    (phases.into_iter().max().unwrap_or(0), fixed_during_bands)
}

/// Splits a surface region into colour channels and coverage.
fn roi_of(surf: &Surface, area: Rect, mask: Option<&Surface>) -> Result<RoiImage> {
    let fmt = surf.format();
    let n = fmt.channels();
    let cc = fmt.mode.color_channels();
    let (w, h) = (area.width() as usize, area.height() as usize);
    let total_px = w.checked_mul(h).and_then(|v| v.checked_mul(cc)).ok_or_else(|| crate::allocation::error("Photomerge", "ROI size overflowed"))?;
    let total_alpha = w.checked_mul(h).ok_or_else(|| crate::allocation::error("Photomerge", "ROI size overflowed"))?;
    let mut px = crate::allocation::capacity(total_px, "Photomerge ROI")?;
    let mut alpha = crate::allocation::capacity(total_alpha, "Photomerge alpha")?;
    if w > 0 && h > 0 {
        let mut row = vec![0.0f32; w * n];
        let mut coverage = Vec::new();
        for y in 0..h {
            let row_rect = Rect::new(area.x0, area.y0 + y as i32, area.x1, area.y0 + y as i32 + 1);
            surf.read_region_into(row_rect, &mut row);
            if let Some(mask) = mask {
                mask.read_region_into(row_rect, &mut coverage);
            }
            for (x, q) in row.chunks_exact(n).enumerate() {
                px.extend_from_slice(&q[..cc]);
                let a = if fmt.alpha { q[n - 1] } else { 1.0 };
                alpha.push(a * coverage.get(x).copied().unwrap_or(1.0));
            }
        }
    }
    Ok(RoiImage { x0: area.x0, y0: area.y0, w, h, ch: cc, px, alpha })
}

/// Placements, source sizes and the panorama offset (for vignette removal).
pub(crate) type BlendGeometry<'a> = (&'a [Placement], &'a [(usize, usize)], (f64, f64));

/// Result of [`seam_blend`]: per input, the pixels to keep (blended inside its seam region)
/// and its mask; plus the blended composite.
pub struct Blended {
    pub layers: Vec<(Surface, Surface)>,
    pub composite: Surface,
    pub gains: Vec<Vec<f32>>,
    pub vignette: [f64; 2],
}

/// How [`seam_blend`] blends: `seamless` blends the bands (else hard seams), `gains` compensates
/// exposure and colour, `geometry` enables vignette removal. `budget` is the bytes of bands built
/// at a time and the cap on any single band (an error beyond it); `None` is 5 GiB batches with
/// no cap.
pub struct BlendOptions<'a> {
    pub seamless: bool,
    pub gains: bool,
    pub geometry: Option<BlendGeometry<'a>>,
    /// Per-source coverage retained after the blend. Photomerge has no existing layer masks.
    pub masks: &'a [Option<Surface>],
    pub budget: Option<usize>,
}

/// Applies the photometric model (gains, vignetting) to `rois`; returns the gains and the vignette.
fn apply_photometric(rois: &mut [RoiImage], fmt: PixelFormat, geometry: Option<BlendGeometry<'_>>, seamless: bool, gains: bool) -> (Vec<Vec<f32>>, [f64; 2]) {
    // Photometric model in panorama coordinates relative to the canvas origin used by placements.
    let shifted: Option<Vec<Placement>> = geometry.map(|(pl, _, off)| pl.iter().map(|p| p.translated(off.0, off.1)).collect());
    let geo = match (&shifted, geometry) {
        (Some(pl), Some((_, sizes, _))) => Some((pl.as_slice(), sizes)),
        _ => None,
    };
    let photo = panorama::photometric(rois, geo, seamless && gains, geo.is_some());
    let vig = photo.vignette != [0.0, 0.0];
    for (i, roi) in rois.iter_mut().enumerate() {
        let ch = roi.ch;
        if photo.gains[i].iter().all(|g| (*g - 1.0).abs() < 1e-6) && !vig {
            continue;
        }
        for y in 0..roi.h {
            for x in 0..roi.w {
                let r2 = if vig && let Some((pl, sizes)) = geo {
                    source_r2(&pl[i], sizes[i], (roi.x0 + x as i32) as f64 + 0.5, (roi.y0 + y as i32) as f64 + 0.5)
                } else {
                    0.0
                };
                let k = y * roi.w + x;
                for c in 0..ch {
                    let v = &mut roi.px[k * ch + c];
                    *v = scale_sample(*v, photo.factor(i, c, r2), fmt);
                }
            }
        }
    }
    (photo.gains, photo.vignette)
}

/// The squared distance of panorama point (`u`, `v`) from the centre of the `size` source that `pl` placed there, over
/// the squared half diagonal (the vignetting radius of [`panorama::Photometric`]); 0 where no source point maps there.
fn source_r2(pl: &Placement, size: (usize, usize), u: f64, v: f64) -> f64 {
    pl.inverse(u, v).map_or(0.0, |(sx, sy)| {
        let (w, h) = (size.0 as f64, size.1 as f64);
        let (dx, dy) = (sx - w / 2.0, sy - h / 2.0);
        (dx * dx + dy * dy) / (w * w / 4.0 + h * h / 4.0)
    })
}

/// A colour sample brightened by the factor `f` (CMYK scales the light, not the ink), within range unless float.
fn scale_sample(v: f32, f: f32, fmt: PixelFormat) -> f32 {
    let v = if fmt.mode == ColorMode::Cmyk { 1.0 - (1.0 - v) * f } else { v * f };
    if fmt.sample == SampleType::F32 { v } else { v.clamp(0.0, 1.0) }
}

/// Vignette estimates read the layers box-averaged to at most this many pixels across: the falloff is smooth, and
/// [`panorama::photometric`] samples about 40 000 points of the overlaps anyway.
const VIGNETTE_SIDE: usize = 1024;

/// The light in `surf`'s colour channels and its coverage, box-averaged over `k × k` pixels on a grid aligned to the
/// origin. The estimate fits light: CMYK reads as the red, green and blue light its inks let through, Lab as one
/// channel, its lightness as encoded luminance ([`lab_light`]).
fn roi_downsampled(surf: &Surface, k: usize) -> Result<RoiImage> {
    let fmt = surf.format();
    let cmyk = fmt.mode == ColorMode::Cmyk;
    let lab = fmt.mode == ColorMode::Lab;
    let n = fmt.channels();
    let cc = match fmt.mode {
        ColorMode::Cmyk => 3,
        ColorMode::Lab => 1,
        mode => mode.color_channels(),
    };
    let b = surf.content_bounds();
    if b.is_empty() {
        return Ok(RoiImage { x0: 0, y0: 0, w: 0, h: 0, ch: cc, px: Vec::new(), alpha: Vec::new() });
    }
    let ki = k as i32;
    let (gx0, gy0) = (b.x0.div_euclid(ki), b.y0.div_euclid(ki));
    let (w, h) = (((b.x1 - gx0 * ki) as usize).div_ceil(k), ((b.y1 - gy0 * ki) as usize).div_ceil(k));
    let overflow = || crate::allocation::error("Auto-Align", "vignette estimate size overflowed");
    let cells = w.checked_mul(h).ok_or_else(overflow)?;
    let samples = cells.checked_mul(cc).ok_or_else(overflow)?;
    let mut px = crate::allocation::capacity(samples, "Auto-Align vignette estimate")?;
    px.resize(samples, 0.0f32);
    let mut alpha = crate::allocation::capacity(cells, "Auto-Align vignette estimate")?;
    alpha.resize(cells, 0.0f32);
    let mut row = vec![0.0f32; w * k * n];
    for y in gy0 * ki..(gy0 + h as i32) * ki {
        surf.read_region_into(Rect::new(gx0 * ki, y, (gx0 + w as i32) * ki, y + 1), &mut row);
        let line = ((y - gy0 * ki) as usize / k) * w;
        for (x, q) in row.chunks_exact(n).enumerate() {
            let cell = line + x / k;
            let a = if fmt.alpha { q[n - 1] } else { 1.0 };
            alpha[cell] += a;
            for c in 0..cc {
                let light = if cmyk {
                    (1.0 - q[c]) * (1.0 - q[3])
                } else if lab {
                    lab_light(q[0])
                } else {
                    q[c]
                };
                px[cell * cc + c] += light * a;
            }
        }
    }
    let area = (k * k) as f32;
    for (cell, a) in alpha.iter_mut().enumerate() {
        for v in &mut px[cell * cc..(cell + 1) * cc] {
            *v = if *a > 0.0 { *v / *a } else { 0.0 };
        }
        *a /= area;
    }
    Ok(RoiImage { x0: gx0, y0: gy0, w, h, ch: cc, px, alpha })
}

/// The vignetting falloff shared by `layers`, each warped into canvas coordinates by its placement from a `size` frame
/// (Auto-Align's Vignette Removal, #14197): Photomerge's estimate from the layers' overlaps, read at most
/// [`VIGNETTE_SIDE`] pixels across. Exposure gains are estimated beside it, so a brighter layer isn't taken for
/// vignetting, and then dropped. `[0, 0]` when the overlaps show none: too few, or every scene point at about the same
/// radius in each layer (a bracket whose layers nearly coincide).
pub fn estimate_vignette(layers: &[(&Surface, &Placement)], size: (usize, usize)) -> Result<[f64; 2]> {
    let area = layers.iter().fold(Rect::EMPTY, |a, (s, _)| a.union(&s.content_bounds()));
    if area.is_empty() {
        return Ok([0.0, 0.0]);
    }
    let k = (area.width().max(area.height()) as usize).div_ceil(VIGNETTE_SIDE).max(1);
    let rois = layers.iter().map(|(s, _)| roi_downsampled(s, k)).collect::<Result<Vec<_>>>()?;
    // The same source points, landing on the `k`× smaller grid: a cell's centre is the centre of its `k × k` pixels.
    let shrink = Homography([1.0 / k as f64, 0.0, 0.0, 0.0, 1.0 / k as f64, 0.0, 0.0, 0.0, 1.0]);
    let placements: Vec<Placement> = layers.iter().map(|(_, pl)| Placement { h: shrink.mul(&pl.h), ..(*pl).clone() }).collect();
    let sizes = vec![size; layers.len()];
    Ok(panorama::photometric(&rois, Some((&placements, &sizes)), true, true).vignette)
}

/// `surf`, warped into canvas coordinates by `pl` from a `size` frame, with the falloff `vignette`
/// ([`estimate_vignette`]) divided out of its colour channels: of the light that CMYK's inks let through
/// ([`brighten_cmyk`]) and of Lab's lightness ([`brighten_lab`]).
pub fn remove_vignette(surf: &Surface, pl: &Placement, size: (usize, usize), vignette: [f64; 2]) -> Surface {
    let fmt = surf.format();
    let (n, cc) = (fmt.channels(), fmt.mode.color_channels());
    let photo = panorama::Photometric { gains: vec![vec![1.0; cc]], vignette };
    let b = surf.content_bounds();
    let mut out = surf.clone();
    let mut row = vec![0.0f32; b.width() as usize * n];
    for y in b.y0..b.y1 {
        let line = Rect::new(b.x0, y, b.x1, y + 1);
        surf.read_region_into(line, &mut row);
        for (x, q) in (b.x0..).zip(row.chunks_exact_mut(n)) {
            let f = photo.factor(0, 0, source_r2(pl, size, x as f64 + 0.5, y as f64 + 0.5));
            match fmt.mode {
                ColorMode::Cmyk => brighten_cmyk(q, f, fmt),
                ColorMode::Lab => brighten_lab(q, f, fmt),
                _ => {
                    for v in &mut q[..cc] {
                        *v = scale_sample(*v, f, fmt);
                    }
                }
            }
        }
        out.write_region(line, &row);
    }
    out
}

/// CMYK pixel `q` with the red, green and blue light its inks let through brightened by the factor `f`, within range
/// unless float. Only C, M and Y thin out while they can carry it; K thins out as far as the brightest light needs, so a
/// grey printed in K alone still brightens.
fn brighten_cmyk(q: &mut [f32], f: f32, fmt: PixelFormat) {
    let float = fmt.sample == SampleType::F32;
    let light: [f32; 3] = std::array::from_fn(|c| {
        let l = (1.0 - q[c]) * (1.0 - q[3]) * f;
        if float { l } else { l.clamp(0.0, 1.0) }
    });
    let k = q[3].min(1.0 - light.iter().fold(0.0f32, |a, l| a.max(*l))).max(0.0);
    if k >= 1.0 {
        return;
    }
    for c in 0..3 {
        let v = 1.0 - light[c] / (1.0 - k);
        q[c] = if float { v } else { v.clamp(0.0, 1.0) };
    }
    q[3] = k;
}

/// CIE L*a*b*'s companding: a tristimulus value relative to white → its `f`, a cube root above a linear toe.
fn lab_f(t: f32) -> f32 {
    if t > (6.0f32 / 29.0).powi(3) { t.cbrt() } else { t / (3.0 * (6.0f32 / 29.0).powi(2)) + 4.0 / 29.0 }
}

/// The inverse of [`lab_f`].
fn lab_f_inv(f: f32) -> f32 {
    if f > 6.0 / 29.0 { f * f * f } else { 3.0 * (6.0f32 / 29.0).powi(2) * (f - 4.0 / 29.0) }
}

/// Lab's encoded L (0..1 for L* 0..100) as the sRGB-encoded luminance the vignette is fitted to and divided out of, as
/// RGB's encoded values are.
fn lab_light(l: f32) -> f32 {
    photocraft_color::convert::linear_to_srgb(lab_f_inv((l * 100.0 + 16.0) / 116.0).max(0.0))
}

/// Lab pixel `q` with its light ([`lab_light`]) brightened by the factor `f`: X, Y and Z grow by the same ratio, as they
/// do when the light itself is brighter, so a neutral pixel stays neutral and a colour keeps its hue and saturation.
fn brighten_lab(q: &mut [f32], f: f32, fmt: PixelFormat) {
    let float = fmt.sample == SampleType::F32;
    let fy = (q[0] * 100.0 + 16.0) / 116.0;
    let (a, b) = (q[1] * 255.0 - 128.0, q[2] * 255.0 - 128.0);
    let xyz = [lab_f_inv(fy + a / 500.0), lab_f_inv(fy), lab_f_inv(fy - b / 200.0)];
    if xyz[1] <= 0.0 {
        return;
    }
    let light = scale_sample(photocraft_color::convert::linear_to_srgb(xyz[1]), f, fmt);
    let grow = photocraft_color::convert::srgb_to_linear(light) / xyz[1];
    let [fx, fy, fz] = xyz.map(|t| lab_f(t * grow));
    let lab = [(116.0 * fy - 16.0) / 100.0, (500.0 * (fx - fy) + 128.0) / 255.0, (200.0 * (fy - fz) + 128.0) / 255.0];
    for (v, n) in q.iter_mut().zip(lab) {
        *v = if float { n } else { n.clamp(0.0, 1.0) };
    }
}

/// Per-image seam weights (1 inside an image's seam region, else 0) over each ROI.
fn compute_seam_weights(rois: &[RoiImage], canvas: Rect, order: &[usize], keep_partial: bool) -> Vec<Vec<f32>> {
    let n = rois.len();
    // Seams on a ≤ 1000 px grid.
    let (cw, chh) = (canvas.width().max(1) as usize, canvas.height().max(1) as usize);
    let s = cw.max(chh).div_ceil(1000).max(1);
    let (gw, gh) = (cw.div_ceil(s), chh.div_ceil(s));
    let mut luma = vec![vec![0.0f32; gw * gh]; n];
    let mut cover = vec![vec![false; gw * gh]; n];
    for (i, roi) in rois.iter().enumerate() {
        let mut acc = vec![(0.0f32, 0.0f32, 0u32); gw * gh];
        for y in 0..roi.h {
            for x in 0..roi.w {
                let (u, v) = ((roi.x0 - canvas.x0) as usize + x, (roi.y0 - canvas.y0) as usize + y);
                let g = (v / s).min(gh - 1) * gw + (u / s).min(gw - 1);
                let k = y * roi.w + x;
                let l = roi.px[k * roi.ch..(k + 1) * roi.ch].iter().sum::<f32>() / roi.ch as f32;
                acc[g].0 += l;
                acc[g].1 += roi.alpha[k];
                acc[g].2 += 1;
            }
        }
        for g in 0..gw * gh {
            let (l, a, c) = acc[g];
            if c > 0 {
                luma[i][g] = l / c as f32;
                cover[i][g] = a / (s * s) as f32 > 0.98;
            }
        }
    }
    let labels = panorama::seam_labels(gw, gh, &luma, &cover, order);
    // Full-resolution weights: the seam label, falling back to the earliest covering image in
    // `order` where the label's image doesn't cover the pixel.
    let alpha_at = |j: usize, x: i32, y: i32| -> f32 {
        let r = &rois[j];
        let (lx, ly) = (x - r.x0, y - r.y0);
        if lx < 0 || ly < 0 || lx as usize >= r.w || ly as usize >= r.h { 0.0 } else { r.alpha[ly as usize * r.w + lx as usize] }
    };
    rois.iter()
        .enumerate()
        .map(|(i, roi)| {
            (0..roi.w * roi.h)
                .map(|k| {
                    let (x, y) = (roi.x0 + (k % roi.w) as i32, roi.y0 + (k / roi.w) as i32);
                    let coverage = roi.alpha[k];
                    if coverage.is_nan() || coverage <= 0.0 || (!keep_partial && coverage < 0.5) {
                        return 0.0;
                    }
                    let (u, v) = ((x - canvas.x0) as usize, (y - canvas.y0) as usize);
                    let lab = labels[(v / s).min(gh - 1) * gw + (u / s).min(gw - 1)];
                    if lab == i as i32 && coverage >= 0.5 {
                        return 1.0;
                    }
                    if lab >= 0 && alpha_at(lab as usize, x, y) >= 0.5 {
                        return 0.0;
                    }
                    let first = order.iter().copied().find(|&j| alpha_at(j, x, y) >= 0.5).or_else(|| {
                        // A vector mask's feather may leave only partial coverage here.
                        if keep_partial {
                            order.iter().rev().copied().filter(|&j| alpha_at(j, x, y) > 0.0).max_by(|&a, &b| alpha_at(a, x, y).total_cmp(&alpha_at(b, x, y)))
                        } else {
                            None
                        }
                    });
                    if first == Some(i) { 1.0 } else { 0.0 }
                })
                .collect()
        })
        .collect()
}

/// The blended composite over `canvas`, its alpha the coverage.
fn build_composite(canvas: Rect, fmt: PixelFormat, blend: &[f32], cov: &[f32]) -> Surface {
    let (cw, chh) = (canvas.width().max(1) as usize, canvas.height().max(1) as usize);
    let cc = fmt.mode.color_channels();
    let nch = fmt.channels();
    let mut composite = Surface::new(fmt);
    if cw > 0 && chh > 0 {
        let mut row_comp = vec![0.0f32; cw * nch];
        for y in 0..chh {
            for x in 0..cw {
                let i = y * cw + x;
                for c in 0..cc {
                    let v = blend[i * cc + c];
                    row_comp[x * nch + c] = if fmt.sample == SampleType::F32 { v } else { v.clamp(0.0, 1.0) };
                }
                row_comp[x * nch + nch - 1] = cov[i];
            }
            let row_area = Rect::new(canvas.x0, canvas.y0 + y as i32, canvas.x1, canvas.y0 + y as i32 + 1);
            composite.write_region(row_area, &row_comp);
        }
        composite.prune();
    }
    composite
}

/// Per input, its pixels (blended inside its seam region when `seamless`) and its seam mask.
fn build_layers(
    rois: &[RoiImage],
    weights: &[Vec<f32>],
    canvas: Rect,
    fmt: PixelFormat,
    blend: &[f32],
    seamless: bool,
    check_cancel: Option<&dyn Fn() -> Result<()>>,
) -> Result<Vec<(Surface, Surface)>> {
    let cw = canvas.width().max(1) as usize;
    let cc = fmt.mode.color_channels();
    let nch = fmt.channels();
    let mut layers = Vec::with_capacity(rois.len());
    for (roi, wt) in rois.iter().zip(weights) {
        if let Some(check) = check_cancel {
            check()?;
        }
        let area = Rect::new(roi.x0, roi.y0, roi.x0 + roi.w as i32, roi.y0 + roi.h as i32);
        let mut ls = Surface::new(fmt);
        let mut ms = Surface::with_default(PixelFormat::GRAY8, &[0.0]);
        if !area.is_empty() && roi.w > 0 && roi.h > 0 {
            let mut row_px = vec![0.0f32; roi.w * nch];
            let mut row_mask = vec![0.0f32; roi.w];
            for y in 0..roi.h {
                let v = (roi.y0 - canvas.y0) as usize + y;
                for x in 0..roi.w {
                    let u = (roi.x0 - canvas.x0) as usize + x;
                    let k = y * roi.w + x;
                    let g = v * cw + u;
                    let inside = wt[k] > 0.5;
                    for c in 0..cc {
                        row_px[x * nch + c] = if inside && seamless { data_clamp(blend[g * cc + c], fmt) } else { roi.px[k * cc + c] };
                    }
                    row_px[x * nch + nch - 1] = roi.alpha[k];
                    row_mask[x] = wt[k];
                }
                let row_area = Rect::new(roi.x0, roi.y0 + y as i32, roi.x0 + roi.w as i32, roi.y0 + y as i32 + 1);
                ls.write_region(row_area, &row_px);
                ms.write_region(row_area, &row_mask);
            }
        }
        ls.prune();
        ms.prune();
        layers.push((ls, ms));
    }
    Ok(layers)
}

/// Gain compensation (+ optional vignetting), seams in `order`, multi-band blending. Inputs are
/// surfaces already in panorama coordinates with alpha. `geometry` enables vignette removal.
pub fn seam_blend(
    warped: Vec<Surface>,
    canvas: Rect,
    order: &[usize],
    opt: BlendOptions<'_>,
    check_cancel: Option<&dyn Fn() -> Result<()>>,
) -> Result<Blended> {
    let n = warped.len();
    let fmt = warped.first().map_or(PixelFormat::RGBA8, Surface::format);
    let mut rois: Vec<RoiImage> = Vec::with_capacity(n);
    for (i, s) in warped.into_iter().enumerate() {
        if let Some(check) = check_cancel {
            check()?;
        }
        let b = s.content_bounds().intersect(&canvas);
        if b.is_empty() {
            rois.push(RoiImage { x0: 0, y0: 0, w: 0, h: 0, ch: fmt.mode.color_channels(), px: Vec::new(), alpha: Vec::new() });
        } else {
            rois.push(roi_of(&s, b, opt.masks.get(i).and_then(Option::as_ref))?);
        }
    }
    let (gains, vignette) = apply_photometric(&mut rois, fmt, opt.geometry, opt.seamless, opt.gains);
    let weights = compute_seam_weights(&rois, canvas, order, opt.masks.iter().any(Option::is_some));
    // Shift ROIs to canvas-relative coordinates for the blend, and back after: a shifted copy
    // would hold every source's pixels twice (#7758).
    for r in &mut rois {
        r.x0 -= canvas.x0;
        r.y0 -= canvas.y0;
    }
    if let Some(check) = check_cancel {
        check()?;
    }
    let (cw, chh) = (canvas.width().max(1) as usize, canvas.height().max(1) as usize);
    let levels = if opt.seamless { panorama::blend_levels(cw, chh).min(7) } else { 1 };
    let band_budget = opt.budget.unwrap_or(panorama::BAND_BUDGET);
    let (blend, cov) = panorama::try_multiband_batched(cw, chh, &rois, &weights, levels, band_budget, opt.budget)?;
    for r in &mut rois {
        r.x0 += canvas.x0;
        r.y0 += canvas.y0;
    }
    if let Some(check) = check_cancel {
        check()?;
    }
    let composite = build_composite(canvas, fmt, &blend, &cov);
    let layers = build_layers(&rois, &weights, canvas, fmt, &blend, opt.seamless, check_cancel)?;
    Ok(Blended { layers, composite, gains, vignette })
}

fn data_clamp(v: f32, fmt: PixelFormat) -> f32 {
    if fmt.sample == SampleType::F32 { v } else { v.clamp(0.0, 1.0) }
}

/// Seam order: the reference first, then by distance of each image's centre from it.
pub fn seam_order(warped: &[Surface], reference: usize) -> Vec<usize> {
    let centre = |s: &Surface| {
        let b = s.content_bounds();
        ((b.x0 + b.x1) as f64 / 2.0, (b.y0 + b.y1) as f64 / 2.0)
    };
    let rc = centre(&warped[reference.min(warped.len() - 1)]);
    let mut order: Vec<usize> = (0..warped.len()).collect();
    order.sort_by(|&a, &b| {
        let (ca, cb) = (centre(&warped[a]), centre(&warped[b]));
        let (da, db) = ((ca.0 - rc.0).hypot(ca.1 - rc.1), (cb.0 - rc.0).hypot(cb.1 - rc.1));
        (a != reference).cmp(&(b != reference)).then(da.total_cmp(&db))
    });
    order
}

// ---------- Photomerge ----------

/// Canonicalize a planar placement only when every corner lands within arithmetic noise
/// of the same integer shift. A fractional translation, skew or other projection still warps.
fn whole_pixel_shift(pl: &Placement, w: usize, h: usize) -> Option<(i32, i32)> {
    const EPSILON: f64 = 1e-6;
    let matrix = plane_matrix(pl, (0.0, 0.0))?;
    let (x, y) = matrix.apply(0.0, 0.0);
    let (dx, dy) = (x.round(), y.round());
    let limit = f64::from(photocraft_algo::transform::WARP_REACH);
    if !((-limit..=limit).contains(&dx) && (-limit..=limit).contains(&dy)) {
        return None;
    }
    let corners = [(0.0, 0.0), (w as f64, 0.0), (0.0, h as f64), (w as f64, h as f64)];
    corners
        .into_iter()
        .all(|(x, y)| {
            let (u, v) = matrix.apply(x, y);
            matrix.w(x, y) > 0.0 && (u - x - dx).abs() <= EPSILON && (v - y - dy).abs() <= EPSILON
        })
        .then_some((dx as i32, dy as i32))
}

/// What Photomerge tells the user when some or all of the images could not be aligned (#14095), as the reference
/// application words it. The merge still runs and every source gets a layer; the names are in the result's `failed`.
pub const PHOTOMERGE_UNALIGNED: &str = "Some images could not be automatically aligned";

/// The gap between two sources in [`unaligned_merge`]'s canvas, in pixels.
const UNALIGNED_GAP: usize = 10;

/// Blend the unaligned stack without changing source pixels. The last source wins where it
/// is opaque (#16709). Earlier sources still contribute where later ones leave holes or
/// partial coverage. Scan one row at a time: the wide side-by-side canvas need not be rendered.
fn blend_unaligned_layers(doc: &mut Document, srcs: &[Source], fmt: PixelFormat, budget: usize, ctx: &crate::jobs::JobCtx) -> Result<()> {
    let source_bytes = unplaced_source_bytes(srcs.iter().map(|s| (s.w, s.h)), fmt.bytes_per_pixel());
    let mask_bytes = unplaced_source_bytes(srcs.iter().map(|s| (s.w, s.h)), 1);
    let width = srcs.iter().map(|s| s.w).max().unwrap_or(0);
    let channels = fmt.channels();
    // Source samples, the mask row and coverage flags; masks themselves use whole gray tiles.
    let row_bytes = width.saturating_mul(channels + 2).saturating_mul(std::mem::size_of::<f32>());
    let needed = source_bytes.saturating_add(mask_bytes).saturating_add(row_bytes);
    if needed > budget {
        return Err(crate::allocation::error(
            "Photomerge",
            &format!(
                "unaligned blend needs about {}, which exceeds the {} budget; use fewer or smaller images, or raise \"memoryBudget\"",
                bytes_text(needed),
                bytes_text(budget)
            ),
        ));
    }
    let mut masks: Vec<_> = srcs.iter().map(|_| LayerMask::hide_all()).collect();
    let mut covered = vec![false; width];
    let mut mask_row = vec![0.0; width];
    let mut pixels = Vec::with_capacity(width * channels);
    for y in 0..doc.size.height as usize {
        ctx.check()?;
        covered.fill(false);
        for (src, mask) in srcs.iter().zip(&mut masks).rev() {
            if y >= src.h || covered[..src.w].iter().all(|&opaque| opaque) {
                continue;
            }
            let row = Rect::new(0, y as i32, src.w as i32, y as i32 + 1);
            src.surf.read_region_into(row, &mut pixels);
            for (x, opaque) in covered[..src.w].iter_mut().enumerate() {
                mask_row[x] = if *opaque { 0.0 } else { 1.0 };
                *opaque |= !fmt.alpha || pixels[x * channels + channels - 1] >= 1.0;
            }
            mask.surface.try_write_region(row, &mask_row[..src.w])?;
        }
    }
    for (layer, mask) in doc.layers.iter_mut().zip(masks.into_iter().rev()) {
        layer.mask = Some(mask);
    }
    ctx.check()
}

struct UnalignedOptions {
    layout: Layout,
    blend: bool,
    keep_unblended: bool,
    budget: usize,
}

/// Photomerge when no image could be aligned (#14095): the unaligned layout. The canvas is as
/// wide as the sources side by side with a 10 px gap between each two and as tall as the
/// tallest, and every source is a layer of its own at 0,0, the first on top.
fn unaligned_merge(
    srcs: &[Source],
    fmt: PixelFormat,
    icc: Option<std::sync::Arc<Vec<u8>>>,
    doc_name: String,
    opt: UnalignedOptions,
    ctx: &crate::jobs::JobCtx,
) -> Result<(Document, Value, Option<Document>)> {
    let cw = srcs.iter().map(|s| s.w).sum::<usize>() + UNALIGNED_GAP * srcs.len().saturating_sub(1);
    let ch = srcs.iter().map(|s| s.h).max().unwrap_or(0);
    if cw == 0 || ch == 0 || cw > 30_000 || ch > 30_000 || (cw as f64) * (ch as f64) > 6.0e8 {
        // The layout choice cannot change this canvas, so the message says the images did not align and why the
        // side-by-side fallback is refused, not "try another layout".
        return Err(EngineError::Other(format!(
            "Photomerge couldn't find enough matching detail between the images, and placing them side by side would make a {cw}×{ch} px panorama, over the size limit"
        )));
    }
    let mut doc = Document::new(doc_name, Size::new(cw as u32, ch as u32), fmt.mode, fmt.sample);
    doc.icc_profile = icc;
    // `layers[0]` is the bottom layer, and the first source goes on top.
    for src in srcs.iter().rev() {
        doc.layers.push(Layer::new(src.name.clone(), LayerContent::Raster(src.surf.clone())));
    }
    let unblended = (opt.blend && opt.keep_unblended).then(|| doc.clone());
    if opt.blend {
        ctx.progress(0.6, "Photomerge: blending images");
        blend_unaligned_layers(&mut doc, srcs, fmt, opt.budget, ctx)?;
    }
    ctx.check()?;
    ctx.progress(1.0, "");
    let names: Vec<String> = srcs.iter().map(|s| s.name.clone()).collect();
    let info = json!({
        "document": Value::Null,
        "layout": opt.layout.name(),
        "aligned": false,
        "placed": [],
        "failed": names,
        "warning": PHOTOMERGE_UNALIGNED,
        // The fallback can blend its overlapping sources, but does not fill the side-by-side canvas.
        "blended": opt.blend,
        "filled": false,
        "width": cw as u32,
        "height": ch as u32,
        "layers": doc.layers.len(),
    });
    Ok((doc, info, unblended))
}

fn photomerge(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.automate.photomerge";
    let t0 = Stopwatch::start();
    let layout_s = p.get("layout").and_then(Value::as_str).unwrap_or("auto");
    let layout =
        Layout::parse(layout_s).ok_or_else(|| bad(cmd, format!("unknown layout `{layout_s}` (auto|perspective|cylindrical|spherical|collage|reposition)")))?;
    let blend = p.get("blend").and_then(Value::as_bool).unwrap_or(true);
    let vignette = p.get("vignetteRemoval").and_then(Value::as_bool).unwrap_or(false);
    let geometric = p.get("geometricCorrection").and_then(Value::as_bool).unwrap_or(false);
    let fill = p.get("contentAwareFill").and_then(Value::as_bool).unwrap_or(false);
    // Resolved before loading: the sources are flattened and retained one at a time, so the
    // budget has to bound them before the first surface is allocated, not after they all exist.
    let budget = photomerge_memory_budget(p);
    // Auto-Blend Layers' first snapshot keeps the aligned layers (#14094). Without a first
    // snapshot (History Options) nothing would hold them, so they are not kept through the blend.
    let first_snapshot = s.prefs().history_options.automatically_create_first_snapshot;
    let keep_aligned = blend && !fill && first_snapshot;
    let (mut srcs, fmt, icc) = load_sources(s, p, cmd, Some(budget))?;
    if srcs.len() < 2 {
        return Err(bad(cmd, "Photomerge needs two or more images"));
    }
    let focal_param = p.get("focalLength").and_then(Value::as_f64).filter(|f| *f > 0.0);
    let doc_name = crate::file_cmds::untitled_name("Untitled_Panorama", |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n));
    // A background job when started with `Session::start` (#210): alignment, warping and
    // blending run on a worker, checking for cancellation between stages and images.
    crate::jobs::run(
        s,
        "Photomerge",
        false,
        move |ctx| {
            ctx.progress(0.0, "Photomerge: aligning images");
            let focal35 = focal_param.or_else(|| exif_focal(&srcs));
            let images: Vec<(&Surface, Rect)> = srcs.iter().map(|s| (&s.surf, Rect::new(0, 0, s.w as i32, s.h as i32))).collect();
            let check_translation = layout == Layout::Auto
                && !geometric
                && focal35.is_none()
                && srcs.iter().all(|s| s.original_format.sample == SampleType::U8 && matches!(s.original_format.mode, ColorMode::Grayscale | ColorMode::Rgb));
            let translation_check = if !check_translation {
                TranslationCheck::Off
            } else if fmt.mode == ColorMode::Rgb && srcs.iter().any(|s| s.original_format.mode == ColorMode::Grayscale) {
                TranslationCheck::GrayscaleLuma
            } else {
                TranslationCheck::StandardLuma
            };
            let opts = AlignOptions { layout, reference: None, geometric, focal: None };
            // No image aligns: the unaligned layout, with the reference's warning (#14095).
            let Some(al) = register_features(&images, opts, focal35, translation_check) else {
                // A cancelled inline call must not open a panorama (CodeRabbit on #16071): the later checks are skipped here.
                ctx.check()?;
                let opt = UnalignedOptions { layout, blend, keep_unblended: first_snapshot, budget };
                return unaligned_merge(&srcs, fmt, icc, doc_name, opt, ctx);
            };
            let t_reg = t0.ms() / 1000.0;
            ctx.check()?;
            ctx.progress(0.35, "Photomerge: warping images");
            let placed: Vec<usize> = (0..srcs.len()).filter(|&i| al.placements.get(i).is_some_and(Option::is_some)).collect();
            // Parallel to `placed`.
            let placements: Vec<(&Placement, Option<(i32, i32)>)> = placed
                .iter()
                .filter_map(|&i| {
                    let pl = al.placements.get(i)?.as_ref()?;
                    Some((pl, whole_pixel_shift(pl, srcs[i].w, srcs[i].h)))
                })
                .collect();
            let failed: Vec<String> = (0..srcs.len()).filter(|&i| al.placements.get(i).is_none_or(Option::is_none)).map(|i| srcs[i].name.clone()).collect();
            // Canvas: union of the placed images.
            let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            // Each placed image's warped extent (the bounds of its placement).
            let mut extents: Vec<(f64, f64)> = Vec::with_capacity(placed.len());
            for (&i, &(pl, shift)) in placed.iter().zip(&placements) {
                let (w, h) = (srcs[i].w as f64, srcs[i].h as f64);
                let b = if let Some((x, y)) = shift {
                    let (x, y) = (f64::from(x), f64::from(y));
                    [x, y, x + w, y + h]
                } else {
                    pl.bounds(w, h)
                };
                extents.push((b[2] - b[0], b[3] - b[1]));
                x0 = x0.min(b[0]);
                y0 = y0.min(b[1]);
                x1 = x1.max(b[2]);
                y1 = y1.max(b[3]);
            }
            let (cw, ch) = ((x1 - x0).ceil(), (y1 - y0).ceil());
            if !(cw.is_finite() && ch.is_finite()) || cw <= 0.0 || ch <= 0.0 || cw > 30_000.0 || ch > 30_000.0 || cw * ch > 6.0e8 {
                return Err(EngineError::Other(format!("the panorama would be {cw}×{ch} px; try another layout")));
            }
            let canvas = Rect::new(0, 0, cw as i32, ch as i32);
            let offset = (-x0.floor(), -y0.floor());
            let sizes: Vec<(usize, usize)> = placed.iter().map(|&i| (srcs[i].w, srcs[i].h)).collect();
            let cc = fmt.mode.color_channels();
            let bpp = fmt.bytes_per_pixel();
            // The estimate follows the warped images (one pixel of slack for sub-pixel bounds), clipped to the canvas.
            let warped_sizes: Vec<(usize, usize)> =
                extents.iter().map(|&(w, h)| ((w.ceil() + 1.0).max(0.0).min(cw) as usize, (h.ceil() + 1.0).max(0.0).min(ch) as usize)).collect();
            let (est_needed, fixed_during_bands) = estimate_photomerge_memory(&sizes, &warped_sizes, cw as usize, ch as usize, cc, bpp, blend, fill);
            // The aligned layers kept for the first snapshot: their warped pixels stay alive
            // through the blend instead of being freed as it reads them.
            let kept =
                if keep_aligned { warped_sizes.iter().map(|&(w, h)| w.saturating_mul(h)).fold(0usize, usize::saturating_add).saturating_mul(bpp) } else { 0 };
            let (est_needed, fixed_during_bands) = (est_needed.saturating_add(kept), fixed_during_bands.saturating_add(kept));
            // The sources that could not be aligned stay as layers of their own (#14095), at their own size.
            let unplaced_bytes = unplaced_source_bytes((0..srcs.len()).filter(|i| !placed.contains(i)).map(|i| (srcs[i].w, srcs[i].h)), bpp);
            let est_needed = est_needed.saturating_add(unplaced_bytes);
            if est_needed > budget {
                let mb_est = est_needed / (1 << 20);
                let mb_budget = budget / (1 << 20);
                return Err(crate::allocation::error(
                    "Photomerge",
                    &format!("estimated memory of {mb_est} MiB exceeds budget of {mb_budget} MiB; use fewer or smaller images, or raise \"memoryBudget\""),
                ));
            }
            let mut warped: Vec<Surface> = Vec::with_capacity(placed.len());
            for (k, (&i, &(pl, shift))) in placed.iter().zip(&placements).enumerate() {
                ctx.check()?;
                ctx.progress(0.35 + 0.25 * k as f32 / placed.len().max(1) as f32, "");
                let src_rect = Rect::new(0, 0, srcs[i].w as i32, srcs[i].h as i32);
                let w = if let Some((dx, dy)) = shift {
                    srcs[i].surf.translated(dx.saturating_add(offset.0 as i32), dy.saturating_add(offset.1 as i32), src_rect)
                } else {
                    warp_placed(&srcs[i].surf, src_rect, (0.0, 0.0), pl, offset, Interp::Bicubic)?
                };
                srcs[i].surf = Surface::new(fmt);
                warped.push(w);
            }
            let t_warp = t0.ms() / 1000.0;
            ctx.check()?;
            ctx.progress(0.6, "Photomerge: blending images");
            let mut doc = Document::new(doc_name, Size::new(cw as u32, ch as u32), fmt.mode, fmt.sample);
            doc.icc_profile = icc;
            let mut info = json!({});
            // Every source's layer, by source index.
            let mut by_source: Vec<(usize, Layer)> = Vec::with_capacity(srcs.len());
            let mut aligned_kept: Option<Vec<Surface>> = None;
            let ref_pos = placed.iter().position(|&i| i == al.reference).unwrap_or(0);
            if blend {
                let pls: Vec<Placement> = placements.iter().map(|(p, _)| (*p).clone()).collect();
                let order = seam_order(&warped, ref_pos);
                let geo = vignette.then_some((pls.as_slice(), sizes.as_slice(), offset));
                let remaining_band_budget = blend_band_budget(budget, fixed_during_bands, unplaced_bytes);
                let check_cancel = || ctx.check();
                // Shares the tiles: the cost is the `kept` bytes charged above.
                let aligned = keep_aligned.then(|| warped.clone());
                let opt = BlendOptions { seamless: true, gains: true, geometry: geo, masks: &[], budget: Some(remaining_band_budget) };
                let b = seam_blend(warped, canvas, &order, opt, Some(&check_cancel))?;
                for (k, (px, mask)) in b.layers.into_iter().enumerate() {
                    let mut l = Layer::new(srcs[placed[k]].name.clone(), LayerContent::Raster(px));
                    let mut m = LayerMask::hide_all();
                    m.surface = mask;
                    l.mask = Some(m);
                    by_source.push((placed[k], l));
                }
                aligned_kept = aligned;
                info = json!({"gains": b.gains, "vignette": b.vignette});
                ctx.check()?;
                if fill {
                    let (filled, selection) = ctx
                        .stage(0.85, 0.99, "Photomerge: filling edges", |ctl| fill_photomerge_edges(&b.composite, canvas, ctl))
                        .map_err(|_| EngineError::Cancelled)?;
                    // The filled layer is named after the first source, and the transparent area it filled stays selected.
                    doc.layers.push(Layer::new(format!("{} (merged)", srcs[0].name), LayerContent::Raster(filled)));
                    doc.selection = selection;
                }
            } else {
                for (k, px) in warped.into_iter().enumerate() {
                    by_source.push((placed[k], Layer::new(srcs[placed[k]].name.clone(), LayerContent::Raster(px))));
                }
            }
            // A source that could not be aligned still gets its layer, unwarped at 0,0 (#14095; where the reference
            // puts it beside aligned ones was not measured).
            for (i, src) in srcs.iter().enumerate().filter(|(i, _)| !placed.contains(i)) {
                by_source.push((i, Layer::new(src.name.clone(), LayerContent::Raster(src.surf.clone()))));
            }
            // `layers[0]` is the bottom layer, and the first source goes on top; the Content-Aware Fill stays above.
            by_source.sort_by_key(|(i, _)| std::cmp::Reverse(*i));
            let fill_layer = (!doc.layers.is_empty()).then(|| doc.layers.remove(0));
            doc.layers.extend(by_source.into_iter().map(|(_, l)| l));
            doc.layers.extend(fill_layer);
            let unblended = aligned_kept.map(|aligned| unblended_layers(&doc, aligned, &placed, srcs.len()));
            let n = doc.layers.len();
            ctx.check()?;
            ctx.progress(1.0, "");
            let warning = (!failed.is_empty()).then_some(PHOTOMERGE_UNALIGNED);
            Ok((
                doc,
                json!({
                    "warning": warning,
                    "document": Value::Null,
                    "layout": al.layout.name(),
                    "reference": srcs[al.reference].name,
                    "focalLength35": al.focal / (srcs.iter().map(|s| s.w.max(s.h)).max().unwrap_or(1) as f64) * 36.0,
                    "geometricK1": al.k1,
                    "rms": al.rms,
                    "pairs": al.pairs,
                    "placed": placed.iter().map(|&i| srcs[i].name.clone()).collect::<Vec<_>>(),
                    "failed": failed,
                    "width": cw as u32,
                    "height": ch as u32,
                    "layers": n,
                    "photometric": info,
                    "ms": {"register": t_reg * 1000.0, "warp": (t_warp - t_reg) * 1000.0, "total": t0.ms()},
                }),
                unblended,
            ))
        },
        move |s, (doc, mut info, unblended): (Document, Value, Option<Document>)| {
            // The unaligned layout can blend, but never fills: name History for what happened.
            let (blend, fill) = if info["aligned"] == json!(false) { (blend, false) } else { (blend, fill) };
            info["document"] = json!(open_photomerge_result(s, doc, unblended, blend, fill));
            Ok(info)
        },
    )
}

/// The blended Photomerge `doc` as it was before Auto-Blend Layers: the same layers (names, ids,
/// order) holding the `aligned` pixels (in `placed` order), in source order, without seam masks.
/// A source that was not placed keeps its layer as it is.
fn unblended_layers(doc: &Document, aligned: Vec<Surface>, placed: &[usize], sources: usize) -> Document {
    let mut d = doc.clone();
    // `layers[0]` is the bottom layer, the last source; the layers hold one source each.
    debug_assert_eq!(d.layers.len(), sources, "one layer per Photomerge source");
    for (l, i) in d.layers.iter_mut().zip((0..sources).rev()) {
        if let Some(k) = placed.iter().position(|&p| p == i) {
            l.content = LayerContent::Raster(aligned[k].clone());
            l.mask = None;
        }
    }
    d
}

/// Opens a Photomerge result with the History and the targeted layers Photoshop leaves (#14094).
/// The History panel holds the first snapshot and one state named after the merge's last step:
/// "Fill" with the fill option, else "Auto-Blend Layers" with Blend Images Together on and "Move"
/// with it off. The Auto-Blend snapshot holds `unblended`, the layers before blending
/// (aligned or unaligned), so going back to it undoes the blend. Blend on targets every source
/// layer, Blend off only the bottom one (the last source); the fill result keeps today's target,
/// its top layer.
fn open_photomerge_result(s: &mut Session, doc: Document, unblended: Option<Document>, blend: bool, fill: bool) -> usize {
    let label = match (blend, fill) {
        (true, true) => "Fill",
        (true, false) => "Auto-Blend Layers",
        (false, _) => "Move",
    };
    let all: Vec<photocraft_doc::LayerId> = doc.layers.iter().map(|l| l.id).collect();
    let bottom = doc.layers.first().map(|l| l.id);
    let idx = s.add_unsaved_document(doc);
    if let Some(st) = s.active_mut() {
        st.history.set_current_label(label);
        // The first snapshot (History Options › Automatically Create First Snapshot) is the
        // document before the step; without it the state before the step is not kept.
        if let Some(d) = unblended
            && st.snapshots().first().is_some_and(|snap| snap.id == 0)
            && let Some(first) = st.snapshots_mut().first_mut()
        {
            first.doc = std::sync::Arc::new(d);
        }
    }
    match (blend, fill) {
        (true, false) => crate::layer_multi_cmds::reselect(s, all, None),
        (false, _) => crate::layer_multi_cmds::reselect(s, bottom.into_iter().collect(), bottom),
        (true, true) => {}
    }
    idx
}

/// A pixel selection of the composite's fully transparent pixels inside the canvas, or `None`
/// when every pixel is covered.
fn uncovered_selection(
    comp: &Surface,
    canvas: Rect,
    ctl: &photocraft_raster::Interrupt<'_>,
) -> std::result::Result<Option<Surface>, photocraft_raster::Cancelled> {
    let n = comp.format().channels();
    let mut sel = Surface::new(PixelFormat::GRAY8);
    let mut any = false;
    for y in canvas.y0..canvas.y1 {
        ctl.check()?;
        let row = Rect::new(canvas.x0, y, canvas.x1, y + 1);
        let hole: Vec<f32> = comp.read_region(row).chunks_exact(n).map(|q| if q[n - 1] > 0.0 { 0.0 } else { 1.0 }).collect();
        if hole.iter().any(|&v| v > 0.0) {
            sel.write_region(row, &hole);
            any = true;
        }
    }
    ctl.check()?;
    if !any {
        return Ok(None);
    }
    sel.prune();
    Ok(Some(sel))
}

/// Fills the composite's transparent areas and returns their selection. Large panoramas use
/// a reduced scale for the content-aware fill.
fn fill_photomerge_edges(
    comp: &Surface,
    canvas: Rect,
    ctl: &photocraft_raster::Interrupt<'_>,
) -> std::result::Result<(Surface, Option<Surface>), photocraft_raster::Cancelled> {
    use photocraft_algo::content_aware::{FillOptions, fill_owned};
    ctl.check()?;
    let fmt = comp.format();
    let n = fmt.channels();
    let (w, h) = (canvas.width() as usize, canvas.height() as usize);
    let k = ((w * h) as f64 / 1.5e6).sqrt().ceil().max(1.0) as usize;
    let (sw, sh) = (w.div_ceil(k), h.div_ceil(k));
    let cc = n - 1;
    let mut small = vec![0.0f32; sw * sh * cc];
    let mut hole = vec![false; sw * sh];
    let mut acc_a = vec![0.0f32; sw * sh];
    let mut cnt = vec![0.0f32; sw * sh];
    for y in 0..h {
        ctl.check()?;
        let row = comp.read_region(Rect::new(canvas.x0, canvas.y0 + y as i32, canvas.x1, canvas.y0 + y as i32 + 1));
        for x in 0..w {
            let i = (y / k) * sw + x / k;
            let px = &row[x * n..(x + 1) * n];
            let a = px[cc];
            for c in 0..cc {
                small[i * cc + c] += px[c] * a;
            }
            acc_a[i] += a;
            cnt[i] += 1.0;
        }
    }
    for y in 0..sh {
        ctl.check()?;
        for i in y * sw..(y + 1) * sw {
            let a = acc_a[i];
            for c in 0..cc {
                small[i * cc + c] = if a > 0.0 { small[i * cc + c] / a } else { 0.0 };
            }
            hole[i] = a / cnt[i].max(1.0) < 0.99;
        }
    }
    let source: Vec<bool> = hole.iter().map(|h| !h).collect();
    let filled = fill_owned(sw, sh, cc, small, &hole, &source, &FillOptions::default(), ctl)?;
    let mut s = Surface::new(fmt);
    for y in 0..h {
        ctl.check()?;
        let area = Rect::new(canvas.x0, canvas.y0 + y as i32, canvas.x1, canvas.y0 + y as i32 + 1);
        let full = comp.read_region(area);
        let mut out = vec![0.0f32; w * n];
        for x in 0..w {
            let o = x * n;
            let a = full[o + cc];
            let i = (y / k) * sw + x / k;
            for c in 0..cc {
                // Bilinear upsampling of the fill under partially covered pixels.
                let fx = ((x as f32 + 0.5) / k as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
                let fy = ((y as f32 + 0.5) / k as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
                let (xi, yi) = (fx as usize, fy as usize);
                let (x2, y2) = ((xi + 1).min(sw - 1), (yi + 1).min(sh - 1));
                let (tx, ty) = (fx - xi as f32, fy - yi as f32);
                let at = |xx: usize, yy: usize| filled[(yy * sw + xx) * cc + c];
                let fv = (at(xi, yi) * (1.0 - tx) + at(x2, yi) * tx) * (1.0 - ty) + (at(xi, y2) * (1.0 - tx) + at(x2, y2) * tx) * ty;
                let _ = i;
                out[o + c] = full[o + c] * a + fv * (1.0 - a);
            }
            out[o + cc] = 1.0;
        }
        s.write_region(area, &out);
    }
    ctl.check()?;
    s.prune();
    let selection = uncovered_selection(comp, canvas, ctl)?;
    Ok((s, selection))
}

// ---------- Merge to HDR Pro ----------

fn shift_rgba(px: &[[f32; 4]], w: usize, h: usize, dx: i32, dy: i32) -> Vec<[f32; 4]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as i32 - dx, (i / w) as i32 - dy);
            px[(y.clamp(0, h as i32 - 1) as usize) * w + x.clamp(0, w as i32 - 1) as usize]
        })
        .collect()
}

/// The most points a Merge to HDR Pro toning curve may have, end points included.
const MAX_HDR_CURVE_POINTS: usize = 16;

/// The Local Adaptation curve takes percentage pairs with an optional boolean Corner flag.
/// The default is smooth. An absent, null or empty curve is the identity.
fn hdr_curve_param(p: &Value, cmd: &str) -> Result<Vec<HdrCurvePoint>> {
    let v = match p.get("curve") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(v) => v,
    };
    let a = v.as_array().ok_or_else(|| bad(cmd, "`curve` is a list of [input %, output %, corner?] points"))?;
    if a.len() > MAX_HDR_CURVE_POINTS {
        return Err(bad(cmd, format!("`curve` takes at most {MAX_HDR_CURVE_POINTS} points")));
    }
    let mut pts = Vec::with_capacity(a.len());
    // Compared as given, before the narrowing to f32 can move either side of a tie.
    let mut prev_input: Option<f64> = None;
    for (i, pt) in a.iter().enumerate() {
        let point = pt.as_array().filter(|values| matches!(values.len(), 2 | 3));
        let xy = point.and_then(|values| Some((values[0].as_f64()?, values[1].as_f64()?)));
        let Some((x, y)) = xy.filter(|(x, y)| (0.0..=100.0).contains(x) && (0.0..=100.0).contains(y)) else {
            return Err(bad(cmd, format!("`curve`[{i}] must be [input %, output %, corner?], with percentages in 0..100")));
        };
        let corner = match point.and_then(|values| values.get(2)) {
            Some(flag) => flag.as_bool().ok_or_else(|| bad(cmd, format!("`curve`[{i}]: corner must be a boolean")))?,
            None => false,
        };
        if prev_input.is_some_and(|px| px >= x) {
            return Err(bad(cmd, format!("`curve`[{i}]: inputs must increase from one point to the next")));
        }
        prev_input = Some(x);
        pts.push(HdrCurvePoint { input: (x / 100.0) as f32, output: (y / 100.0) as f32, corner });
    }
    Ok(pts)
}

fn merge_to_hdr(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.automate.mergeToHdrPro";
    let curve = hdr_curve_param(p, cmd)?;
    let t0 = Stopwatch::start();
    let (srcs, _fmt, icc) = load_sources(s, p, cmd, None)?;
    if srcs.len() < 2 {
        return Err(bad(cmd, "Merge to HDR Pro needs two or more exposures"));
    }
    let (w, h) = (srcs[0].w, srcs[0].h);
    if srcs.iter().any(|s| s.w != w || s.h != h) {
        return Err(EngineError::Other("Images to be merged must be the same size".into()));
    }
    let area = Rect::new(0, 0, w as i32, h as i32);
    let mut imgs: Vec<Vec<[f32; 4]>> = srcs
        .iter()
        .map(|s| {
            let mut v = vec![[0.0f32; 4]; w * h];
            s.surf.read_rgba_into(area, &mut v);
            v
        })
        .collect();
    // Exposures: explicit EV, EXIF, or estimated.
    let (exposures, source): (Vec<f64>, &str) = match p.get("exposures").and_then(Value::as_array) {
        Some(a) if a.len() == srcs.len() => (a.iter().map(|v| 2f64.powf(v.as_f64().unwrap_or(0.0))).collect(), "params"),
        Some(_) => return Err(bad(cmd, "`exposures` needs one EV value per image")),
        None => match srcs.iter().map(|s| s.exif.exposure_factor()).collect::<Option<Vec<f64>>>() {
            Some(e) => (e, "exif"),
            None => {
                let refs: Vec<&[[f32; 4]]> = imgs.iter().map(Vec::as_slice).collect();
                (hdr::estimate_exposures(&refs), "estimated")
            }
        },
    };
    if exposures.iter().any(|e| !(e.is_finite() && *e > 0.0)) {
        return Err(bad(cmd, "exposures must be positive"));
    }
    // Alignment (Ward's MTB) to the middle exposure, on a downsampled grey copy.
    let mut order: Vec<usize> = (0..srcs.len()).collect();
    order.sort_by(|&a, &b| exposures[a].total_cmp(&exposures[b]));
    let mid = order[order.len() / 2];
    let mut offsets = vec![(0, 0); srcs.len()];
    if p.get("align").and_then(Value::as_bool).unwrap_or(true) {
        let k = w.max(h).div_ceil(1536).max(1);
        let grey = |im: &[[f32; 4]]| -> (usize, usize, Vec<f32>) {
            let (sw, sh) = (w.div_ceil(k), h.div_ceil(k));
            let mut g = vec![0.0f32; sw * sh];
            let mut c = vec![0.0f32; sw * sh];
            for (i, q) in im.iter().enumerate() {
                let j = (i / w / k) * sw + (i % w) / k;
                g[j] += (54.0 * q[0] + 183.0 * q[1] + 19.0 * q[2]) / 256.0;
                c[j] += 1.0;
            }
            (sw, sh, g.iter().zip(&c).map(|(a, b)| a / b.max(1.0)).collect())
        };
        let (sw, sh, gref) = grey(&imgs[mid]);
        for i in 0..srcs.len() {
            if i == mid {
                continue;
            }
            let (_, _, gi) = grey(&imgs[i]);
            let (dx, dy) = hdr::mtb_offset(sw, sh, &gref, &gi, 5);
            offsets[i] = (dx * k as i32, dy * k as i32);
            if offsets[i] != (0, 0) {
                imgs[i] = shift_rgba(&imgs[i], w, h, offsets[i].0, offsets[i].1);
            }
        }
    }
    let ghost_base = p.get("ghostBase").and_then(Value::as_u64).map(|v| v as usize);
    if ghost_base.is_some_and(|g| g >= srcs.len()) {
        return Err(bad(cmd, "`ghostBase` is an image index"));
    }
    let refs: Vec<&[[f32; 4]]> = imgs.iter().map(Vec::as_slice).collect();
    let merge = if source == "params" { hdr::merge_manual } else { hdr::merge };
    let merged = merge(
        w,
        h,
        &refs,
        &MergeOptions {
            exposures: exposures.clone(),
            remove_ghosts: p.get("removeGhosts").and_then(Value::as_bool).unwrap_or(false),
            ghost_base,
            response: None,
        },
    );
    let mode = p.get("mode").and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string()))).unwrap_or_else(|| "16".into());
    let (depth, mut px) = match mode.as_str() {
        "32" => (SampleType::F32, merged.px.clone()),
        "16" | "8" => {
            let method = p.get("method").and_then(Value::as_str).unwrap_or("localAdaptation");
            let f = |k: &str, d: f64| p.get(k).and_then(Value::as_f64).unwrap_or(d) as f32;
            let tm = match method {
                "localAdaptation" => ToneMethod::LocalAdaptation(HdrToning {
                    radius: f("radius", 6.0).round().clamp(1.0, 500.0),
                    strength: f("strength", 0.53).clamp(0.1, 4.0),
                    gamma: f("gamma", 1.0).clamp(0.01, 9.99),
                    exposure: f("exposure", 0.0).clamp(-5.0, 5.0),
                    detail: f("detail", 30.0).clamp(-100.0, 300.0),
                    shadow: f("shadow", 0.0).clamp(-100.0, 100.0),
                    highlight: f("highlight", 0.0).clamp(-100.0, 100.0),
                    vibrance: f("vibrance", 0.0).clamp(-100.0, 100.0),
                    saturation: f("saturation", 20.0).clamp(-100.0, 100.0),
                    curve,
                }),
                "exposureGamma" => ToneMethod::ExposureGamma { exposure: f("exposure", 0.0).clamp(-5.0, 5.0), gamma: f("gamma", 1.0).clamp(0.01, 9.0) },
                "highlightCompression" => ToneMethod::HighlightCompression,
                "equalizeHistogram" => ToneMethod::EqualizeHistogram,
                other => return Err(bad(cmd, format!("unknown method `{other}` (localAdaptation|exposureGamma|highlightCompression|equalizeHistogram)"))),
            };
            let mut v = merged.px.clone();
            hdr::tone_map(&mut v, w, h, &tm);
            (if mode == "16" { SampleType::U16 } else { SampleType::U8 }, v)
        }
        other => return Err(bad(cmd, format!("`mode` must be 32|16|8, not {other}"))),
    };
    for q in px.iter_mut() {
        q[3] = 1.0;
    }
    let mut doc = Document::new(format!("Untitled_HDR{}", s.documents().len() + 1), Size::new(w as u32, h as u32), ColorMode::Rgb, depth);
    doc.icc_profile = if depth == SampleType::F32 { Some(craft_cms::builtin::Builtin::LinearSrgb.profile().to_bytes()) } else { icc };
    let fmt = doc.pixel_format();
    let n = fmt.channels();
    let mut data = vec![0.0f32; w * h * n];
    for (q, o) in px.iter().zip(data.chunks_exact_mut(n)) {
        photocraft_raster::from_rgba_into(&fmt, *q, o);
    }
    let mut surf = Surface::new(fmt);
    surf.write_region(area, &data);
    // The merged result is opaque: a real Background, as Crop and Straighten makes.
    let mut bg = Layer::new("Background", LayerContent::Raster(surf));
    bg.locks.transparency = true;
    bg.locks.position = true;
    doc.layers.push(bg);
    let idx = s.add_unsaved_document(doc);
    let ev0 = exposures[order[0]];
    Ok(json!({
        "document": idx,
        "mode": mode,
        "exposureSource": source,
        "ev": exposures.iter().map(|e| (e / ev0).log2()).collect::<Vec<_>>(),
        "offsets": offsets,
        "ghostBase": merged.ghost_base,
        "ghostFraction": merged.ghost_fraction,
        "stops": merged.stops,
        "ms": t0.ms(),
    }))
}

// ---------- Crop and Straighten Photos ----------

/// Paints the pixels outside the selection (holes, gaps between regions) in
/// the median colour of the selection's edge, so detection sees them as
/// background and finds no photo there. Returns false when no pixel is at
/// least half selected (a faint feathered selection), so the caller refuses
/// instead of searching the unmasked area.
fn mask_unselected(sel: &Surface, area: Rect, w: usize, h: usize, rgba: &mut [[f32; 4]]) -> bool {
    let mut cov = Vec::new();
    sel.read_region_into(area, &mut cov);
    let ch = sel.channels().max(1);
    let inside: Vec<bool> = cov.chunks_exact(ch).map(|p| p[0] >= 0.5).collect();
    if inside.len() != w * h || rgba.len() != w * h {
        return true;
    }
    if !inside.iter().any(|&b| b) {
        return false;
    }
    if inside.iter().all(|&b| b) {
        return true;
    }
    let is_in = |x: usize, y: usize| inside.get(y * w + x).copied().unwrap_or(false);
    let mut edge = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let on_edge = x == 0 || y == 0 || x + 1 == w || y + 1 == h || !is_in(x - 1, y) || !is_in(x + 1, y) || !is_in(x, y - 1) || !is_in(x, y + 1);
            if is_in(x, y)
                && on_edge
                && let Some(q) = rgba.get(y * w + x)
            {
                edge.push(*q);
            }
        }
    }
    let bg: [f32; 4] = std::array::from_fn(|c| {
        let mut v: Vec<f32> = edge.iter().map(|p| p[c]).collect();
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(1.0)
    });
    for (q, &keep) in rgba.iter_mut().zip(&inside) {
        if !keep {
            *q = bg;
        }
    }
    true
}

/// Whether `ext` names a file format the app opens, so a document opened from it carries it in its name: the formats of
/// the registry, the ones Open As reads (codecs, camera raws, Affinity, Krita, GIMP...) and `.tx` textures.
fn is_file_extension(ext: &str) -> bool {
    photocraft_formats::from_extension(ext).is_some() || crate::file_cmds::is_open_as_format(ext) || ext.eq_ignore_ascii_case("tx")
}

/// The name of the `n`th copy, counted from 1 (#29948): the document's name without the extension of a file format the app
/// opens (`.xcf.gz` included) and " copy", from the second one on with the number.
fn copy_name(name: &str, n: usize) -> String {
    // `.xcf.gz` is two suffixes; the last one alone would leave `.xcf` in the name.
    let gimp = name
        .len()
        .checked_sub(".xcf.gz".len())
        .and_then(|at| name.get(..at).zip(name.get(at..)))
        .filter(|(_, tail)| tail.eq_ignore_ascii_case(".xcf.gz"))
        .map(|(stem, _)| stem);
    let stem = match (gimp, name.rsplit_once('.')) {
        (Some(stem), _) if !stem.is_empty() => stem,
        // `Scan 1.5`, `Scan.v2` and `Report.draft` have no extension: their tails name no file format.
        (_, Some((stem, ext))) if !stem.is_empty() && !ext.is_empty() && is_file_extension(ext) => stem,
        _ => name,
    };
    if n < 2 { format!("{stem} copy") } else { format!("{stem} copy {n}") }
}

/// Why Crop and Straighten Photos stops when several layers are selected (#29953); its menu item stays enabled for them.
/// A group among them was not measured.
pub(crate) fn several_layers_refusal(s: &Session) -> Result<()> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let layers = st.selected_layers();
    let group = |id: &photocraft_doc::LayerId| matches!(st.doc.layer(*id).map(|l| &l.content), Some(LayerContent::Group(_)));
    if layers.len() > 1 && !layers.iter().any(group) {
        return Err(EngineError::Other("several layers are selected; select one layer to crop its photos".into()));
    }
    Ok(())
}

/// Validate the selected layer, then open cropped scan photos. The source document only loses its selection.
fn crop_and_straighten(s: &mut Session, _p: &Value) -> Result<Value> {
    crop_ready(s)?;
    several_layers_refusal(s)?;
    let source = s.active_index().ok_or(EngineError::NoDocument)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let doc = st.doc.clone();
    let fmt = doc.pixel_format();
    let flat = flattened(&doc, fmt);
    let canvas = doc.bounds();
    // Like Photoshop, only the selected area is searched when there is a selection.
    let area = doc.selection.as_ref().map_or(canvas, |m| m.content_bounds().intersect(&canvas));
    if area.is_empty() {
        return Err(EngineError::Other("the selection is empty".into()));
    }
    let (w, h) = (area.width() as usize, area.height() as usize);
    let mut rgba = vec![[0.0f32; 4]; w * h];
    flat.read_rgba_into(area, &mut rgba);
    // Transparent pixels count as background.
    for q in rgba.iter_mut() {
        if q[3] < 1.0 {
            let a = q[3];
            for v in &mut q[..3] {
                *v = *v * a + (1.0 - a);
            }
        }
    }
    if let Some(sel) = &doc.selection
        && !mask_unselected(sel, area, w, h, &mut rgba)
    {
        return Err(EngineError::Other("no pixels are more than 50% selected".into()));
    }
    let mut found = scancrop::find_photos(w, h, &rgba);
    for f in &mut found {
        f.center = [f.center[0] + f64::from(area.x0), f.center[1] + f64::from(area.y0)];
    }
    if found.is_empty() {
        return Err(EngineError::Other("no photos found on a uniform background".into()));
    }
    let first = s.documents().len();
    let removed_before = s.samplers_removed;
    let mut out = Vec::new();
    let build = (|| -> Result<()> {
        for (k, f) in found.iter().enumerate() {
            let (pw, ph) = (f.width.round().max(1.0) as u32, f.height.round().max(1.0) as u32);
            let x = (f.center[0] - f64::from(pw) / 2.0).round() as i32;
            let y = (f.center[1] - f64::from(ph) / 2.0).round() as i32;
            // The frame's origin is whole pixels, and the turned copy gets the exact centre, so the rounding is not twice.
            s.set_active(source);
            let dup = crate::image_cmds::duplicate_with_source(s, &json!({"name": copy_name(&doc.name, k + 1)}))?;
            let idx = dup["document"].as_u64().map_or(first + k, |i| i as usize);
            crate::image_cmds::crop_with(
                s,
                &json!({
                    "x": x,
                    "y": y,
                    "width": pw,
                    "height": ph,
                    "angle": f.angle,
                    "deleteCroppedPixels": true,
                }),
                false,
                true,
                Some(f.center),
            )?;
            out.push(json!({"document": idx, "width": pw, "height": ph, "angle": f.angle, "center": f.center}));
        }
        // The run uses up the selection (#29955). Every copy is ready, so a failure above kept it, and we switch
        // back to the scan to drop its selection in one undoable step. A failure here closes the copies too.
        if doc.selection.is_some() && !out.is_empty() {
            s.set_active(source);
            s.edit("Crop and Straighten Photos", |doc, _| {
                doc.selection = None;
                Ok(())
            })?;
        }
        Ok(())
    })();
    // The copies carry the scan's Color Sampler points, and each crop drops those outside its photo. That happens
    // to the copies, not the scan, so it is not reported as removed points, on success and on failure alike.
    s.samplers_removed = removed_before;
    if let Err(err) = build {
        while s.documents().len() > first {
            s.close(s.documents().len() - 1);
        }
        s.set_active(source);
        return Err(err);
    }
    // The first copy is in front afterwards, not the last one (#29950).
    if s.documents().len() > first {
        s.set_active(first);
    }
    Ok(json!({"photos": out}))
}

// ---------- specs ----------

/// Crop needs a selected, visible, pixel-unlocked layer, including inherited state.
fn crop_ready(s: &Session) -> Result<()> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if st.doc.mode == ColorMode::Indexed {
        return Err(EngineError::Other("not available for Indexed Color documents".into()));
    }
    let id = st.active_layer.ok_or_else(|| EngineError::Other("no layer selected".into()))?;
    let path = st.doc.path_of(id).ok_or(EngineError::NoLayer(id))?;
    if !st.doc.shown_at(&path) {
        return Err(EngineError::Other("the selected layer is hidden".into()));
    }
    crate::commands::check_pixels_unlocked(&st.doc, id)
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "file.automate.photomerge",
            label: "Photomerge…",
            menu: &["File", "Automate"],
            shortcut: None,
            params: r##"{"paths":[str]|folder,"useOpenDocuments":bool=false,"layout":"auto|perspective|cylindrical|spherical|collage|reposition","blend":bool=true,"vignetteRemoval":bool=false,"geometricCorrection":bool=false,"contentAwareFill":bool=false,"focalLength":mm=0 (35 mm equivalent; 0 = EXIF or estimated),"memoryBudget":bytes? (defaults to half of RAM, capped by available memory on Linux)} → new document, one masked layer per image"##,
            enabled: always,
            run: photomerge,
            journal: true,
        },
        CommandSpec {
            id: "file.automate.mergeToHdrPro",
            label: "Merge to HDR Pro…",
            menu: &["File", "Automate"],
            shortcut: None,
            params: r##"{"paths":[str]|folder,"useOpenDocuments":bool=false,"exposures":[ev]? (default EXIF, else estimated),"align":bool=true,"removeGhosts":bool=false,"ghostBase":int?,"mode":"32|16|8"="16","method":"localAdaptation|exposureGamma|highlightCompression|equalizeHistogram","radius":1..500 (whole number)=6,"strength":0.1..4=0.53,"gamma":0.01..9.99 (Exposure and Gamma: 0.01..9)=1,"exposure":-5..5=0,"detail":-100..300=30,"shadow":-100..100=0,"highlight":-100..100=0,"vibrance":-100..100=0,"saturation":-100..100=20,"curve":[[input %,output %,corner?:bool],…] 0..100 (localAdaptation: luminance curve, smooth points unless corner is true, inputs strictly increasing, at most 16 points; empty or absent is identity)} → new document (32-bit linear, or tone-mapped 16/8-bit; Local Adaptation's `shadow` is accepted and has no effect yet, #14724)"##,
            enabled: always,
            run: merge_to_hdr,
            journal: true,
        },
        CommandSpec {
            id: "file.automate.cropAndStraightenPhotos",
            label: "Crop and Straighten Photos",
            menu: &["File", "Automate"],
            shortcut: None,
            params: "{} → one new document per photo found on the scan (inside the selection when there is one)",
            enabled: |s| crop_ready(s).map_err(|e| e.to_string()),
            run: crop_and_straighten,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod crop_straighten_active_document_tests;
#[cfg(test)]
mod crop_straighten_layers_tests;
#[cfg(test)]
mod crop_straighten_names_tests;
#[cfg(test)]
mod crop_straighten_selection_tests;
#[cfg(test)]
mod crop_straighten_two_layers_tests;
#[cfg(test)]
mod hdr_ghost_exposure_tests;
#[cfg(test)]
mod merge_hdr_curve_tests;
#[cfg(test)]
mod merge_hdr_defaults_tests;
#[cfg(test)]
mod photomerge_fill_layer_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod photomerge_name_tests;

#[cfg(test)]
mod merge_orientation_tests;

#[cfg(test)]
mod photomerge_unaligned_tests;

#[cfg(test)]
mod photomerge_history_tests;

#[cfg(test)]
mod hdr_white_balance_tests;
