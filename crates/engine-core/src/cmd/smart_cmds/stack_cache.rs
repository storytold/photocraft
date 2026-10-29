//! Stages of smart object renders: the placed source and the result after each visible smart
//! filter, keyed by everything that produced them. A re-render starts from the deepest cached
//! stage, so editing filter `i` only reruns the filters from `i` up: hiding or tweaking the top
//! filter of a long stack doesn't rerun the expensive filters under it.

use std::sync::{Mutex, PoisonError};

use photocraft_color::PixelFormat;
use photocraft_doc::{SmartFilter, SmartObject};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

/// blake3 of a stage's inputs: the source contents, the placement and the filters so far.
pub(super) type StageKey = [u8; 32];

#[derive(Clone)]
pub(super) struct Stage {
    pub surface: Surface,
    /// Where filters repeat edge pixels: the canvas ∪ the placed content.
    pub extent: Rect,
}

struct Entry {
    key: StageKey,
    stage: Stage,
    bytes: usize,
}

/// Most recently used last.
static STAGES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
const ENTRIES: usize = 64;
/// Accounted tile bytes; a stage larger than this on its own isn't kept.
#[cfg(not(target_arch = "wasm32"))]
pub const BUDGET: usize = 768 << 20;
#[cfg(target_arch = "wasm32")]
pub const BUDGET: usize = 256 << 20;

/// The first stage: what placing `bytes` (the source contents) through the smart object's
/// transform, warp or perspective gives at pixel format `fmt` on `canvas`.
pub(super) fn placed_key(bytes: &[u8], fmt: PixelFormat, sm: &SmartObject, canvas: Rect) -> StageKey {
    let mut h = blake3::Hasher::new();
    h.update(bytes);
    if let Some(options) = sm.pdf_import.filter(|options| *options != Default::default()) {
        h.update(b"\0pdf-import\0");
        h.update(&[options.mode as u8, options.crop_box as u8, options.color_mode as u8, options.depth as u8, u8::from(options.anti_alias)]);
        h.update(&options.page.to_le_bytes());
        h.update(&options.dpi.to_bits().to_le_bytes());
        match options.pixel_size {
            Some((width, height)) => {
                h.update(&[1]);
                h.update(&width.to_le_bytes());
                h.update(&height.to_le_bytes());
            }
            None => {
                h.update(&[0]);
            }
        }
        match options.image {
            Some(image) => {
                h.update(&[1]);
                h.update(&image.to_le_bytes());
            }
            None => {
                h.update(&[0]);
            }
        }
    }
    for v in sm.transform.m {
        h.update(&v.to_bits().to_le_bytes());
    }
    h.update(format!("{fmt:?}|{:?}|{:?}|{:?}|{:?}|{canvas:?}", sm.warp, sm.perspective, sm.stack_mode, sm.sampling()).as_bytes());
    *h.finalize().as_bytes()
}

/// The stage after applying `f` to stage `below`. `rgb_document` is whether the document is in RGB
/// mode (or there is none): Indexed and Multichannel documents share the RGB pixel format, so
/// their placed stages are the same, but Custom divides and rounds differently in them.
pub(super) fn filter_key(below: &StageKey, f: &SmartFilter, mask: Option<&photocraft_doc::LayerMask>, rgb_document: bool) -> StageKey {
    let mut h = blake3::Hasher::new();
    h.update(below);
    h.update(&[u8::from(rgb_document)]);
    h.update(format!("{}\0{}\0{:?}\0", f.command, f.params, f.blend).as_bytes());
    h.update(&f.opacity.to_bits().to_le_bytes());
    // A plug-in that is not installed leaves the pixels as they are; its folder may answer after this render.
    if f.command == crate::plugin_cmds::RUN {
        h.update(&photocraft_plugins::registry::revision().to_le_bytes());
    }
    // Equalize's histogram depends on coverage; downstream stages inherit this key.
    if f.command == "image.adjustments.equalize"
        && let Some(mask) = mask.filter(|m| m.enabled)
    {
        h.update(format!("{:?}|{}", mask.surface.format(), mask.density).as_bytes());
        h.update(mask.surface.default_bytes());
        let mut tiles: Vec<_> = mask.surface.tiles().collect();
        tiles.sort_by_key(|(coord, _)| **coord);
        for (coord, tile) in tiles {
            h.update(format!("{coord:?}").as_bytes());
            h.update(&tile.bytes());
        }
    }
    // Desaturate rounds differently under a filter mask that limits it; downstream stages inherit this key.
    if f.command == "image.adjustments.desaturate" {
        h.update(&[u8::from(mask.is_some_and(super::rendering::mask_limits))]);
    }
    *h.finalize().as_bytes()
}

pub(super) fn get(key: &StageKey) -> Option<Stage> {
    let mut c = STAGES.lock().unwrap_or_else(PoisonError::into_inner);
    let i = c.iter().position(|e| e.key == *key)?;
    let e = c.remove(i);
    let stage = e.stage.clone();
    c.push(e);
    Some(stage)
}

pub(super) fn put(key: StageKey, stage: &Stage) {
    let bytes = surface_bytes(&stage.surface);
    if bytes > BUDGET {
        return;
    }
    let mut c = STAGES.lock().unwrap_or_else(PoisonError::into_inner);
    c.retain(|e| e.key != key);
    c.push(Entry { key, stage: stage.clone(), bytes });
    while c.len() > ENTRIES || c.iter().map(|e| e.bytes).sum::<usize>() > BUDGET {
        c.remove(0);
    }
}

/// Bytes held by cached stages.
pub fn bytes() -> usize {
    STAGES.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|e| e.bytes).sum()
}

/// Drop every cached stage (Edit › Purge › All). Returns the bytes released.
pub fn purge() -> usize {
    let mut c = STAGES.lock().unwrap_or_else(PoisonError::into_inner);
    let freed = c.iter().map(|e| e.bytes).sum();
    c.clear();
    freed
}

/// Bytes a surface holds: its default pixel and every tile.
pub(super) fn surface_bytes(s: &Surface) -> usize {
    // Tiles shared with the document (or another stage) are charged anyway: the cache is what
    // keeps them alive once the document moves on.
    s.tiles().fold(s.default_bytes().len(), |n, (_, t)| n.saturating_add(t.len()))
}
