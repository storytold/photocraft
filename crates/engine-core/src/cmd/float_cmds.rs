//! Floating selection: the selected pixels of a layer cut out and moved as a piece, without
//! touching the document until the piece is dropped.
//!
//! - `select.float {"dx","dy","copy"}` cuts the selected pixels of the active layer into a floating
//!   piece (the first time; `copy` leaves them and floats a duplicate) and moves it by whole
//!   pixels. Further calls move the same piece; nothing new is cut. The Move tool, the marquee and
//!   lasso ⌘-drags and the Move tool's arrow keys all move selected pixels this way.
//! - `select.drop` drops the piece into its layer and moves the selection with it, as one history
//!   step.
//! - Any other command drops the piece first (so it lands exactly where it was shown), except Undo,
//!   which puts it back where it was cut (nothing was changed yet), and `history.selectState`,
//!   which puts it back and then returns to the chosen state.
//!
//! While floating, the document is unchanged; [`displayed`] gives the document with the piece at
//! its offset, for the canvas. The selection stays where it was until the drop, when it becomes
//! the piece's outline ([`CutParts::outline`]); the canvas shows that outline from the start.

use std::sync::Arc;

use photocraft_color::{ColorMode, PixelFormat};
use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{DocState, EngineError, Result, Session};

/// Why [`float`] refuses a selection that covers only transparent pixels of the layer (#27188). The canvas shows it
/// as an alert.
pub const EMPTY_AREA_ERROR: &str = "Nothing to move: the selected area is empty.";

/// A layer split by its selection: the layer with the selected pixels cut out, and the cut pixels
/// (cropped to the selection). Splitting touches only the selection's area, and placing the piece
/// ([`CutParts::moved`]) only the piece's: the cut-out layer's other tiles are shared.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct CutParts {
    pub layer: LayerId,
    rest: Surface,
    piece: Surface,
    piece_bounds: photocraft_geom::Rect,
    /// The selection the moved pixels take, unmoved: the alpha the piece took, the selection
    /// limited to the layer's transparency (Photoshop shrinks the marching ants to the piece as the
    /// drag starts, #7538). `None` keeps the selection: a mask has no transparency, and an empty
    /// piece no outline.
    outline: Option<Surface>,
    /// The pieces are the layer's mask (`"target":"mask"`), not its pixels.
    mask: bool,
    /// The selection covers no pixel of the layer, only transparency.
    empty: bool,
}

impl CutParts {
    /// Selected pixels in source-document coordinates, including soft coverage.
    pub(crate) fn selected_pixels(&self) -> &Surface {
        &self.piece
    }

    /// Whether the floating piece contains a layer mask rather than layer pixels.
    pub(crate) fn is_mask(&self) -> bool {
        self.mask
    }

    /// Split `layer` of `doc` by its selection. With `copy` the selected pixels stay in the layer
    /// too (the piece is a duplicate). Without, they leave a transparent hole, or on the Background,
    /// which can't hold transparency, one filled with `background` (Photoshop). Errors without a
    /// selection or pixels. With `mask` the layer's mask is split instead of its pixels; the hole it
    /// leaves takes the background colour (as on the Background layer).
    pub fn new(doc: &Document, layer: LayerId, copy: bool, background: [f32; 4], mask: bool) -> Result<Self> {
        Self::cut(doc, layer, copy, background, mask, CutUse::Float { shared: 0 })
    }

    /// The selected pixels of `layer` as a copy for another document ([`CutParts::selected_pixels`]): nothing is moved
    /// or composited, so a large selection is not charged for a drag preview, and the fully selected tiles the piece
    /// shares with the layer are not charged for pixel storage.
    pub(crate) fn for_transfer(doc: &Document, layer: LayerId, background: [f32; 4]) -> Result<Self> {
        Self::cut(doc, layer, true, background, false, CutUse::Transfer { shared: 0 })
    }

    fn cut(doc: &Document, layer: LayerId, copy: bool, background: [f32; 4], mask: bool, use_: CutUse) -> Result<Self> {
        let sel = doc.selection.as_ref().ok_or_else(|| EngineError::Other("no selection".into()))?;
        let l = doc.layer(layer).ok_or(EngineError::NoLayer(layer))?;
        let surf = if mask {
            &l.mask.as_ref().ok_or_else(|| EngineError::Other("the layer has no mask".into()))?.surface
        } else {
            let LayerContent::Raster(surf) = &l.content else {
                return Err(EngineError::Other("the layer has no pixels to move".into()));
            };
            surf
        };
        let fmt = surf.format();
        let with_alpha = PixelFormat::new(fmt.mode, fmt.sample, true);
        // A mask has no alpha: it keeps its format, and the cut leaves background colour.
        let base = if mask || fmt == with_alpha { surf.clone() } else { surf.convert(with_alpha) };
        let mut rest = base.clone();
        let mut piece = Surface::new(with_alpha);
        let mut outline: Option<Surface> = None;
        let fill = !copy && (mask || doc.is_background(layer));
        // Pixels equal to a surface's default are not in its content bounds, so a selection or a layer with a visible
        // default is taken over the area it implies, not over its stored pixels alone (#29466).
        // Alpha is read numerically: negative zero is transparent too.
        let visible_default = !mask && photocraft_color::read_sample(base.default_bytes(), with_alpha.sample, with_alpha.mode.color_channels()) > 0.0;
        let layer_extent = if mask {
            doc.bounds()
        } else if visible_default {
            // The canvas, and any stored pixels beyond it.
            doc.bounds().union(&base.content_bounds())
        } else {
            base.content_bounds()
        };
        let sel_clear = selection_default_clear(sel);
        // A selection whose default covers pixels takes in the whole layer extent, as well as what it holds beyond it.
        let selected = if sel_clear { sel.content_bounds() } else { layer_extent.union(&sel.content_bounds()) };
        // A visible default continues past the canvas: pixels the selection holds there are the layer's too, even
        // where they equal the default and so are no stored content (a piece dropped beyond the canvas, then moved back).
        let b = if visible_default { selected } else { selected.intersect(&layer_extent) };
        // A layer's visible default, and a mask under a selection that covers pixels by default, make the cut take in the
        // whole area, which stores a tile for each of its coordinates: its buffers are checked before anything is cut.
        if (visible_default || (mask && !sel_clear)) && !b.is_empty() {
            let src_tiles = if sel_clear { sel.tiles().filter(|(c, _)| !c.rect().intersect(&b).is_empty()).count() as u64 } else { b.tile_count() };
            let sel_format = sel.format();
            let bytes = |use_: CutUse| {
                if !mask {
                    return cut_memory_bytes(b, src_tiles, &with_alpha, &sel_format, copy, use_);
                }
                // A mask has no outline and keeps its own format. The background colour that takes the cut's place is one
                // solid tile where the selection is whole by default (and not 32-bit): only its stored tiles differ.
                let solid_rest = !selection_default_clear(sel)
                    && sel.default_pixel().first().is_some_and(|v| *v >= 1.0)
                    && sel_format.sample != photocraft_color::SampleType::F32;
                let remainder_tiles = match () {
                    () if copy => 0,
                    () if solid_rest => sel.tiles().filter(|(c, _)| !c.rect().intersect(&b).is_empty()).count() as u64,
                    () => src_tiles,
                };
                cut_storage_bytes(b, src_tiles, remainder_tiles, &with_alpha, &base.format(), None, use_)
            };
            let mut use_ = use_;
            // Counting the shared tiles reads the selection, so it is left to a cut that would be refused without it. A
            // copy leaves the layer's tiles as they are, so the fully selected ones are the piece's too; a cut edits
            // them, and stays charged for each. A mask piece is converted, so it shares none.
            if !mask && copy && bytes(use_) > crate::allocation::MAX_DENSE_BYTES {
                use_ = use_.sharing(shared_tile_count(&base, sel, b)?);
            }
            refuse_over_limit(b, bytes(use_))?;
        }
        if !b.is_empty() {
            piece = cut_piece(&base, sel, b, with_alpha)?;
            // The moved pixels' selection is what they took with them: the alpha the piece
            // holds, which is the selection limited to the layer's own coverage (Photoshop's
            // marching ants hug the piece as the drag starts, #7538). A mask has no outline.
            if !mask {
                outline = Some(piece_outline(&piece, sel.format().sample)?);
            }
            if fill {
                let opaque_bg = [background[0], background[1], background[2], 1.0];
                crate::pixels::try_fill_surface(&mut rest, b, opaque_bg, Some(sel), false)?;
                if mask {
                    rest.prune();
                }
            } else if !copy && !mask {
                crate::pixels::try_lift_coverage(&mut rest, b, sel)?;
            }
        }
        let piece_bounds = piece.content_bounds();
        let outline = outline.filter(|o| !o.content_bounds().is_empty());
        // Judge the cut pixels too: the outline rounds faint alpha to the selection's depth.
        // A mask has a value everywhere, and a Multichannel document's pixels are its inks.
        let empty = !mask && outline.is_none() && !has_visible_pixel(&piece) && !crate::layer_multi_cmds::moves_inks(doc, layer);
        Ok(Self { layer, rest, piece, piece_bounds, outline, mask, empty })
    }

    /// `Err` while a tile of the cut-out layer, the piece or its outline is unreadable on the scratch disk. A document
    /// built by placing the piece then holds zeros that its own health check can't see.
    pub fn scratch_health(&self) -> std::result::Result<(), String> {
        self.rest.scratch_health()?;
        self.piece.scratch_health()?;
        self.outline.as_ref().map_or(Ok(()), Surface::scratch_health)
    }

    /// The selection the moved pixels take, where they were cut (`None`: the selection stays).
    pub fn outline(&self) -> Option<&Surface> {
        self.outline.as_ref()
    }

    /// `doc` with the piece moved by whole pixels (dx, dy) over the cut-out layer.
    pub fn moved(&self, doc: &Document, dx: i32, dy: i32) -> Result<Document> {
        let mut d = doc.clone();
        self.place(&mut d, dx, dy)?;
        Ok(d)
    }

    /// Put the piece, moved by (dx, dy), over the cut-out layer (or mask) of `doc`.
    fn place(&self, doc: &mut Document, dx: i32, dy: i32) -> Result<()> {
        let l = doc.layer_mut(self.layer).ok_or(EngineError::NoLayer(self.layer))?;
        if !self.mask && l.generative.is_some() {
            return Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into()));
        }
        let surf = if self.mask {
            l.mask.as_mut().map(|m| &mut m.surface).ok_or_else(|| EngineError::Other("the layer has no mask".into()))?
        } else {
            l.surface_mut().ok_or_else(|| EngineError::Other("the layer has no pixels to move".into()))?
        };
        *surf = self.placed(dx, dy)?;
        Ok(())
    }

    /// The cut-out layer's surface (or mask) with the piece moved by (dx, dy) over it: what [`CutParts::place`] writes,
    /// without a document to put it in.
    pub(crate) fn placed(&self, dx: i32, dy: i32) -> Result<Surface> {
        if self.piece_bounds.is_empty() {
            return Ok(self.rest.clone());
        }
        let mut out = self.rest.clone();
        let piece = self.piece.translated(dx, dy, self.piece_bounds);
        if self.mask {
            crate::pixel_fill::composite_over(&mut out, &piece, self.piece_bounds.translate(dx, dy), None)?;
        } else {
            // A destination tile that cannot be allocated fails the placement, rather than leave the piece's pixels out.
            crate::transform_cmds::composite_over_checked(&mut out, &piece, &photocraft_raster::Interrupt::default())?;
        }
        Ok(out)
    }
}

/// What a cut is for: it decides which buffers [`cut_storage_bytes`] charges.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CutUse {
    /// A floating piece: cut-out layer, outline, and the shifted and composited pixels of every drag preview. `shared`
    /// of the piece's tiles are the layer's own, fully selected tiles, which the piece shares instead of copying.
    Float { shared: u64 },
    /// Only the selected pixels, copied into another document. `shared` of the tiles are the layer's own, fully
    /// selected tiles, which the piece shares instead of copying.
    Transfer { shared: u64 },
}

impl CutUse {
    /// The same use, with `shared` of the piece's tiles shared with the layer.
    fn sharing(self, shared: u64) -> Self {
        match self {
            Self::Float { .. } => Self::Float { shared },
            Self::Transfer { .. } => Self::Transfer { shared },
        }
    }
}

/// Whether the selection's default leaves pixels it does not hold unselected.
pub(crate) fn selection_default_clear(sel: &Surface) -> bool {
    sel.default_pixel().first().is_none_or(|v| *v <= 0.0)
}

/// Bytes of tile storage a layer cut over `src_tiles` tiles of an `area` can hold at once: [`cut_storage_bytes`] with
/// the cut-out layer's edited tiles unless the pixels stay (`copy`), all in the `pixels` format.
fn cut_memory_bytes(
    area: photocraft_geom::Rect,
    src_tiles: u64,
    pixels: &PixelFormat,
    outline: &photocraft_color::PixelFormat,
    copy: bool,
    use_: CutUse,
) -> u64 {
    cut_storage_bytes(area, src_tiles, if copy { 0 } else { src_tiles }, pixels, pixels, Some(outline), use_)
}

/// Bytes of tile storage a cut over `src_tiles` tiles of an `area` can hold at once: the piece in the `piece` format,
/// `remainder_tiles` tiles of the cut-out layer (or mask) in the `layer` format, the `outline` if there is one, and for
/// a float the shifted piece and the composited layer. A drag moves tiles by any offset, so each lands on up to four
/// tiles (both axes cross a tile edge), and the moved piece cannot touch more tiles than its bounds shifted by a part
/// of a tile do: one more column and row than `area` spans.
fn cut_storage_bytes(
    area: photocraft_geom::Rect,
    src_tiles: u64,
    remainder_tiles: u64,
    piece: &PixelFormat,
    layer: &PixelFormat,
    outline: Option<&PixelFormat>,
    use_: CutUse,
) -> u64 {
    use photocraft_geom::TileCoord;
    use photocraft_raster::stored_tiles_bytes as bytes;
    let outline_bytes = outline.map_or(0, |o| bytes(src_tiles, o));
    if area.is_empty() {
        return 0;
    }
    let (a, z) = (TileCoord::containing(area.x0, area.y0), TileCoord::containing(area.x1 - 1, area.y1 - 1));
    let (cols, rows) = ((i64::from(z.tx) - i64::from(a.tx) + 1) as u64, (i64::from(z.ty) - i64::from(a.ty) + 1) as u64);
    let moved = src_tiles.saturating_mul(4).min(cols.saturating_add(1).saturating_mul(rows.saturating_add(1)));
    let pieces = |shared: u64| bytes(src_tiles.saturating_sub(shared), piece);
    let buffers = match use_ {
        CutUse::Transfer { shared } => pieces(shared),
        // The piece; the cut-out layer's edited tiles; the shifted piece and the composited layer tiles.
        CutUse::Float { shared } => {
            pieces(shared).saturating_add(bytes(remainder_tiles, layer)).saturating_add(bytes(moved, piece)).saturating_add(bytes(moved, layer))
        }
    };
    buffers.saturating_add(outline_bytes)
}

/// How many stored tiles of `base` [`cut_piece`] shares with its piece: those inside `b` that the selection covers
/// throughout.
fn shared_tile_count(base: &Surface, sel: &Surface, b: photocraft_geom::Rect) -> Result<u64> {
    use rayon::prelude::*;
    let mut coords = crate::allocation::capacity(base.tiles().count(), "floating selection")?;
    coords.extend(base.tiles().map(|(c, _)| *c).filter(|c| b.contains_rect(&c.rect())));
    Ok(coords.into_par_iter().filter(|c| crate::pixel_fill::Mask::of(sel, *c).full(c.rect())).count() as u64)
}

/// Refuses a cut of `area` that needs `bytes` of tile storage, if that is past the working-memory limit.
fn refuse_over_limit(area: photocraft_geom::Rect, bytes: u64) -> Result<()> {
    if bytes <= crate::allocation::MAX_DENSE_BYTES {
        return Ok(());
    }
    Err(EngineError::Other(format!(
        "floating selection would need {} MB of working memory for a {} x {} px area (limit {} MB); the document was not changed",
        bytes >> 20,
        area.width(),
        area.height(),
        crate::allocation::MAX_DENSE_BYTES >> 20
    )))
}

/// Extract the selected pixels of `base` over `b` into a `with_alpha` surface, tile by tile in
/// parallel. Fully selected tiles on an alpha surface share `base`'s `Arc<Tile>` directly.
fn cut_piece(base: &Surface, sel: &Surface, b: photocraft_geom::Rect, with_alpha: PixelFormat) -> Result<Surface> {
    use photocraft_color::{SampleType, read_sample};
    use photocraft_geom::{TILE_SIZE, TileCoord};
    use photocraft_raster::Tile;
    use rayon::prelude::*;

    let mut piece = Surface::new(with_alpha);
    let src_fmt = base.format();
    let same_fmt = src_fmt == with_alpha;
    let n = with_alpha.channels();
    let a = n - 1;
    let dst_bpp = with_alpha.bytes_per_pixel();
    let src_bpp = src_fmt.bytes_per_pixel();
    let sb = with_alpha.sample.bytes();
    let alpha_off = dst_bpp - sb;
    let src_empty_default = same_fmt && base.default_bytes().iter().all(|&v| v == 0);
    let oom = |e| EngineError::Other(format!("not enough memory while floating selection ({e}); the document was not changed"));
    // Only tiles that can hold a piece of the result are visited. With an empty source default,
    // that is the source's stored tiles; with an empty selection default, the selection's. Two
    // distant tiles make `b` a grid of millions of tiles that hold nothing, so the full grid is
    // walked only when neither default is empty, after checking what it could produce.
    let sel_default_empty = selection_default_clear(sel);
    let stored = |s: &Surface| s.tiles().map(|(c, _)| *c).filter(|c| !c.rect().intersect(&b).is_empty()).collect::<Vec<_>>();
    let coords: Vec<TileCoord> = if src_empty_default {
        stored(base)
    } else if sel_default_empty {
        stored(sel)
    } else {
        crate::allocation::check_dense(b, dst_bpp as u64, "floating selection")?;
        let mut coords = crate::allocation::capacity(usize::try_from(b.tile_count()).unwrap_or(usize::MAX), "floating selection")?;
        coords.extend(b.tiles());
        coords
    };
    let tiles = coords
        .into_par_iter()
        .map(|tc| -> Result<Option<(TileCoord, Arc<Tile>)>> {
            let tr = tc.rect().intersect(&b);
            let mask = crate::pixel_fill::Mask::of(sel, tc);
            if mask.empty(tr) {
                return Ok(None);
            }
            let src_tile = base.tile(tc);
            if same_fmt && src_tile.is_none() && src_empty_default {
                return Ok(None);
            }
            if same_fmt
                && tr == tc.rect()
                && mask.full(tr)
                && let Some(t) = src_tile
            {
                return Ok(Some((tc, t.clone())));
            }
            let src_guard = src_tile.map(|t| t.bytes());
            let src_bytes: &[u8] = src_guard.as_deref().unwrap_or(base.default_bytes());
            let mut out = piece.try_default_tile().map_err(oom)?;
            let mut out_bytes = out.bytes_mut();
            let mut px = [0.0f32; 8];
            let mut has_content = false;
            for y in tr.y0..tr.y1 {
                let row = (y - tc.ty * TILE_SIZE) as usize * TILE_SIZE as usize;
                for x in tr.x0..tr.x1 {
                    let k = mask.at(x, y);
                    if k <= 0.0 {
                        continue;
                    }
                    let idx = row + (x - tc.tx * TILE_SIZE) as usize;
                    let dst_i = idx * dst_bpp;
                    let Some(dst_px) = out_bytes.get_mut(dst_i..dst_i + dst_bpp) else { continue };
                    let src_i = if src_bytes.len() == src_bpp { 0 } else { idx * src_bpp };
                    let Some(src_px) = src_bytes.get(src_i..src_i + src_bpp) else { continue };
                    if same_fmt && k >= 1.0 {
                        if src_px.iter().any(|&v| v != 0) {
                            dst_px.copy_from_slice(src_px);
                            has_content = true;
                        }
                        continue;
                    }
                    if same_fmt {
                        for (c, v) in px.iter_mut().enumerate().take(n) {
                            *v = read_sample(src_px, src_fmt.sample, c);
                        }
                        // The selection lifts its share of a pixel's coverage, up to all of it
                        // (Photoshop): a layer's own transparency, loaded as the selection, lifts
                        // it whole (#7655). An opaque pixel splits as k and 1 − k.
                        px[a] = px[a].min(k);
                    } else {
                        for (c, v) in px.iter_mut().enumerate().take(a) {
                            *v = read_sample(src_px, src_fmt.sample, c);
                        }
                        px[a] = k;
                    }
                    if px[a] <= 0.0 {
                        continue;
                    }
                    photocraft_raster::encode_pixel(&with_alpha, &px[..n], dst_px);
                    let non_zero = match with_alpha.sample {
                        SampleType::U8 => dst_px.get(alpha_off) != Some(&0) || dst_px.iter().any(|&v| v != 0),
                        SampleType::U16 => dst_px.get(alpha_off..dst_bpp) != Some(&[0, 0]) || dst_px.iter().any(|&v| v != 0),
                        SampleType::F32 => dst_px.iter().any(|&v| v != 0),
                    };
                    has_content |= non_zero;
                }
            }
            drop(out_bytes);
            Ok(has_content.then(|| (tc, Arc::new(out))))
        })
        .collect::<Result<Vec<_>>>()?;
    piece.put_tiles(tiles.into_iter().flatten());
    Ok(piece)
}

/// Whether any pixel of `piece` has an alpha above 0, read as a number: a 32-bit -0.0 is transparent. A tile that can't
/// be read back counts as visible, so its pixels are never taken for an empty area.
fn has_visible_pixel(piece: &Surface) -> bool {
    let fmt = piece.format();
    let (bpp, a) = (fmt.bytes_per_pixel().max(1), fmt.channels().saturating_sub(1));
    let visible = |px: &[u8]| photocraft_color::read_sample(px, fmt.sample, a) > 0.0;
    piece.tiles().any(|(_, t)| t.try_bytes().map_or(true, |bytes| bytes.chunks_exact(bpp).any(visible)))
}

/// The selection a piece's pixels take: its alpha as a grayscale mask in `sample`, built tile by
/// tile in parallel from the piece's own tiles. A fully opaque piece tile shares one solid tile,
/// and a tile with no coverage is left out. (Reading the whole piece as one `f32` region and
/// writing it back took over a second on the UI thread for a large selection.)
pub(crate) fn piece_outline(piece: &Surface, sample: photocraft_color::SampleType) -> Result<Surface> {
    use photocraft_color::read_sample;
    use photocraft_geom::TileCoord;
    use photocraft_raster::Tile;
    use rayon::prelude::*;

    let fmt = piece.format();
    let (bpp, a) = (fmt.bytes_per_pixel(), fmt.channels().saturating_sub(1));
    let ofmt = PixelFormat::new(ColorMode::Grayscale, sample, false);
    let obpp = ofmt.bytes_per_pixel();
    let mut o = Surface::new(ofmt);
    if bpp == 0 || obpp == 0 || obpp > 8 {
        return Ok(o);
    }
    let oom = |e| EngineError::Other(format!("not enough memory while floating selection ({e}); the document was not changed"));
    let solid = o.try_solid_tile(&[1.0]).map_err(oom)?;
    let mut src = crate::allocation::capacity(piece.tiles().count(), "floating selection")?;
    src.extend(piece.tiles().map(|(&tc, t)| (tc, t.clone())));
    let blank = &o;
    let tiles = src
        .into_par_iter()
        .map(|(tc, t): (TileCoord, Arc<Tile>)| -> Result<Option<(TileCoord, Arc<Tile>)>> {
            // A tile that can't be read back fails the float, rather than leave its part of the
            // outline out: a scratch file problem, not a lack of memory.
            let tb = t.try_bytes().map_err(|e| {
                EngineError::Other(format!(
                    "could not read the selection's pixels back from the scratch file ({e}) while floating it; the document was not changed"
                ))
            })?;
            let mut out = blank.try_default_tile().map_err(oom)?;
            let (mut any, mut full) = (false, true);
            {
                let mut ob = out.bytes_mut();
                let mut enc = [0u8; 8];
                let Some(enc) = enc.get_mut(..obpp) else { return Ok(None) };
                for (px, dst) in tb.chunks_exact(bpp).zip(ob.chunks_exact_mut(obpp)) {
                    let v = read_sample(px, fmt.sample, a);
                    full &= v >= 1.0;
                    if v <= 0.0 {
                        continue;
                    }
                    photocraft_raster::encode_pixel(&ofmt, &[v], enc);
                    if enc.iter().any(|&b| b != 0) {
                        dst.copy_from_slice(enc);
                        any = true;
                    }
                }
            }
            Ok(if full { Some((tc, solid.clone())) } else { any.then(|| (tc, Arc::new(out))) })
        })
        .collect::<Result<Vec<_>>>()?;
    o.put_tiles(tiles.into_iter().flatten());
    Ok(o)
}

/// A piece floating `offset` whole pixels from where it was cut, over document `revision`.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct Floating {
    pub layer: LayerId,
    pub offset: (i32, i32),
    pub revision: u64,
    pub parts: Arc<CutParts>,
    /// The piece has been moved at least once, even if it is back where it was cut (nudged away
    /// and back): its selection is the moved pixels' then, as each of Photoshop's nudges leaves it.
    pub moved: bool,
    /// History step name when dropped; `None` is "Move". The Move tool names a ⌥-drag copy "Duplicate".
    pub step_name: Option<String>,
}

/// The floating piece of `st`, if it is still valid (the document hasn't changed under it).
pub fn floating(st: &DocState) -> Option<&Floating> {
    st.floating.as_ref().filter(|f| f.revision == st.revision && st.doc.selection.is_some())
}

/// The selection `st` has once its floating piece drops ([`drop_floating`]), which a command that
/// drops it works on: the piece's outline (else the selection) at the piece's offset. Without a
/// floating piece, the selection as it is.
pub fn selection_after_drop(st: &DocState) -> Option<std::borrow::Cow<'_, Surface>> {
    match floating(st) {
        Some(f) => selection_dropped_at(st, f, f.offset),
        None => st.doc.selection.as_ref().map(std::borrow::Cow::Borrowed),
    }
}

/// The selection `st` has once `f` drops at (`dx`, `dy`) from where it was cut.
fn selection_dropped_at<'a>(st: &'a DocState, f: &'a Floating, (dx, dy): (i32, i32)) -> Option<std::borrow::Cow<'a, Surface>> {
    use std::borrow::Cow;
    if (dx, dy) == (0, 0) {
        // Back where it was cut: a piece that moved away and back keeps its outline.
        return f.parts.outline().filter(|_| f.moved).or(st.doc.selection.as_ref()).map(Cow::Borrowed);
    }
    f.parts.outline().or(st.doc.selection.as_ref()).map(|sel| Cow::Owned(photocraft_algo::resample::translate_surface(sel, dx, dy)))
}

/// The document as shown while a piece floats `extra` further than its offset (a drag of it in
/// progress); `None` when nothing floats.
pub fn displayed(st: &DocState, extra: (i32, i32)) -> Option<Document> {
    let f = floating(st)?;
    let (dx, dy) = (f.offset.0.saturating_add(extra.0), f.offset.1.saturating_add(extra.1));
    if (dx, dy) == (0, 0) {
        // A drop at the origin keeps the original pixels. Re-compositing the piece would
        // change translucent pixels, most visibly when a copy overlaps its source.
        return Some((*st.doc).clone());
    }
    f.parts.moved(&st.doc, dx, dy).ok()
}

/// The document [`drop_floating`] leaves when the piece drops `extra` further than its offset: the
/// layer with the piece in place, and the selection moved with it. `None` when nothing floats.
pub fn dropped(st: &DocState, extra: (i32, i32)) -> Option<Document> {
    let f = floating(st)?;
    let mut doc = displayed(st, extra)?;
    let offset = (f.offset.0.saturating_add(extra.0), f.offset.1.saturating_add(extra.1));
    doc.selection = selection_dropped_at(st, f, offset).map(std::borrow::Cow::into_owned);
    Some(doc)
}

fn int_param(p: &Value, key: &str) -> i32 {
    p.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()).map_or(0, |v| v.round().clamp(-1e7, 1e7) as i32)
}

fn can_float(s: &Session) -> std::result::Result<(), String> {
    can_float_with(s, false)
}

/// [`can_float`] for `target`: a mask target floats the active layer's mask even when the layer
/// has no raster pixels of its own (e.g. an adjustment layer).
pub(crate) fn can_float_with(s: &Session, mask: bool) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document")?;
    if floating(st).is_some() {
        return Ok(());
    }
    if st.doc.selection.is_none() {
        return Err("there is no selection".into());
    }
    let l = st.active_layer.and_then(|id| st.doc.layer(id)).ok_or("no active layer")?;
    if mask {
        if l.mask.is_none() {
            return Err("the layer has no mask".into());
        }
    } else if !matches!(l.content, LayerContent::Raster(_)) {
        return Err("the active layer has no pixels to move".into());
    } else if l.generative.is_some() {
        return Err(crate::generative_cmds::PAINT_REFUSAL.into());
    }
    if locked_for_float(&st.doc, l) {
        return Err(format!("layer \"{}\" is locked", l.name));
    }
    Ok(())
}

/// Do `l`'s locks (its own, or a locked group's: `effective_locks`) stop its selected pixels
/// floating? The Background is position-locked, but its selected pixels move (Photoshop).
pub fn locked_for_float(doc: &Document, l: &photocraft_doc::Layer) -> bool {
    let locks = doc.effective_locks(l.id);
    locks.all || (locks.position && !doc.is_background(l.id))
}

/// Do `l`'s locks stop a Move-tool drag of its selected pixels? Those of [`locked_for_float`], and Lock image pixels
/// too: dragging selected pixels needs pixel access (#18131). `select.float` itself, and with it the arrow-key nudge
/// of the selected pixels, keeps [`locked_for_float`]: that case is not measured.
pub fn locked_for_pixel_drag(doc: &Document, l: &photocraft_doc::Layer) -> bool {
    locked_for_float(doc, l) || doc.effective_locks(l.id).pixels
}

fn float(s: &mut Session, p: &Value) -> Result<Value> {
    let (dx, dy) = (int_param(p, "dx"), int_param(p, "dy"));
    let copy = p.get("copy").and_then(Value::as_bool).unwrap_or(false);
    // A name for the History step that drops the piece: short and not blank, else the default.
    let step_name = p.get("stepName").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= 64).map(str::to_string);
    let background = s.tools.background;
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    if floating(st).is_none() {
        let layer = st.active_layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
        let mask = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Mask;
        if !mask && st.doc.layer(layer).is_some_and(|l| l.generative.is_some()) {
            return Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into()));
        }
        let parts = CutParts::new(&st.doc, layer, copy, background, mask)?;
        // Nothing floats, so the selection stays and no step is recorded, as the reference application does (#27188).
        if parts.empty {
            return Err(EngineError::Other(EMPTY_AREA_ERROR.into()));
        }
        st.floating = Some(Floating { layer, offset: (0, 0), revision: st.revision, parts: Arc::new(parts), moved: false, step_name });
    }
    let f = st.floating.as_mut().ok_or(EngineError::NoDocument)?;
    f.offset = (f.offset.0.saturating_add(dx), f.offset.1.saturating_add(dy));
    f.moved |= (dx, dy) != (0, 0);
    Ok(json!({"layer": f.layer.0, "offset": [f.offset.0, f.offset.1]}))
}

/// Drop the floating piece into its layer and move the selection with it, shrunk to the piece's
/// outline (one history step).
pub fn drop_floating(s: &mut Session) -> Result<Value> {
    let Some(st) = s.active_mut() else { return Ok(json!({"dropped": false})) };
    let Some(f) = floating(st).cloned() else {
        st.floating = None;
        return Ok(json!({"dropped": false}));
    };
    st.floating = None;
    let name = f.step_name.clone().unwrap_or_else(|| "Move".to_string());
    let (dx, dy) = f.offset;
    if (dx, dy) == (0, 0) {
        // Back where it was cut: the pixels are as they were. A piece that never moved (a click)
        // changes nothing; one nudged away and back keeps the moved pixels' selection (#7538).
        if let Some(outline) = f.parts.outline().filter(|_| f.moved) {
            let outline = outline.clone();
            s.edit(&name, |doc, _| {
                doc.selection = Some(outline);
                Ok(())
            })?;
        }
        return Ok(json!({"dropped": true, "offset": [0, 0]}));
    }
    let placed = s.edit(&name, |doc, _| {
        f.parts.place(doc, dx, dy)?;
        let sel = f.parts.outline().or(doc.selection.as_ref());
        doc.selection = sel.map(|sel| photocraft_algo::resample::translate_surface(sel, dx, dy));
        Ok(())
    });
    // A drop that fails (a moved mask that cannot be allocated) changed nothing: the piece floats on.
    if placed.is_err()
        && let Some(st) = s.active_mut()
    {
        st.floating = Some(f);
    }
    placed?;
    Ok(json!({"dropped": true, "offset": [dx, dy]}))
}

/// Commands that leave a floating piece floating: its own, and ones that don't touch documents, such as the libraries', which
/// add no History step (#31322). `library.applyItem` drops the piece itself when it is about to change the document (#31325).
fn keeps_floating(id: &str) -> bool {
    matches!(
        id,
        "select.float"
            | "select.drop"
            | "file.export.saveForWebLegacy"
            | "layer.copyToDocument"
            // They read the document as opened, never the open one (#28251).
            | "document.before"
            | "document.openBefore"
            | "file.scripts.imageProcessor"
            | "brush.mixer.sample"
            | "brush.mixer.load"
            | "brush.mixer.clean"
            // Reorders the open documents: a tab dragged along the strip, a floating window docked last (#26018).
            | "document.move"
            // Content Credentials change a setting of the document, no pixels, and add no History step (#27779).
            | crate::file_cmds::SET_CONTENT_CREDENTIALS
            // Auto-size Canvas / Shrinkwrap change per-document options without touching pixels or History (#30865).
            | crate::artboard_cmds::AUTO_SIZE_CANVAS_COMMAND
            // Shadows/Highlights settings files: Load… and Save… read and write a file, not a document.
            | "shadowsHighlights.presets.save"
            | "shadowsHighlights.presets.load"
            // Hide Symmetry only hides the axis on the canvas (#17380).
            | "paint.symmetryHide"
            // The key left of 1 only changes which channels the canvas shows (#29289).
            | "channel.toggleColors"
            // AI Blend into Scene has no AI service to run it yet: it refuses and changes nothing (#19634).
            // Drop the piece for it once a service can take the job.
            | "layer.blendIntoScene"
            // Save Levels Preset only reads a Levels layer's settings: the piece neither is touched nor needs
            // settling for it, and a failed write afterwards must not leave a History step behind.
            | "levels.presets.save"
            // They read their file once, refuse what they must and then drop the piece themselves (#31490).
            | "type.characterStyle.load"
            | "type.paragraphStyle.load"
            // Opens the frames as a new document and leaves the open one as it was, a floating piece included (#26742).
            | "file.import.videoFramesToLayers"
    ) || ["view.", "window.", "help.", "prefs.", "library."].iter().any(|p| id.starts_with(p))
}

/// Commands that step the history over a floating piece instead of dropping it: Undo, Redo and
/// the History panel's steps and states ([`before_command`] puts the piece back or keeps it).
fn steps_over_piece(id: &str) -> bool {
    matches!(id, "edit.undo" | "history.stepBackward" | "edit.redo" | "history.stepForward" | "history.selectState")
}

/// Will [`before_command`] drop a floating piece for command `id`? `Session::dispatch` checks
/// whether such a command may run before the drop, so a refused one leaves the piece floating:
/// no drop, no History step, the selection where it was (#13169).
pub fn drops_for(s: &Session, id: &str) -> bool {
    s.active().is_some_and(|st| floating(st).is_some()) && !steps_over_piece(id) && !keeps_floating(id)
}

/// Before any command (`Session::dispatch`): Undo puts a floating piece back (and is used up:
/// returns its result); every other command but the floating ones drops it first.
pub(crate) fn before_command(s: &mut Session, id: &str) -> Result<Option<Value>> {
    // Runs before every command: read through `active`, and borrow the document to change only to drop a stale
    // float, since the borrow moves its `Tracked` revision.
    let Some(st) = s.active() else { return Ok(None) };
    if floating(st).is_none() {
        if st.floating.is_some()
            && let Some(st) = s.active_mut()
        {
            st.floating = None;
        }
        return Ok(None);
    }
    let Some(st) = s.active_mut() else { return Ok(None) };
    match id {
        // Edit › Undo and the History panel's Step Backward step back over the move itself.
        "edit.undo" | "history.stepBackward" => {
            st.floating = None;
            Ok(Some(json!({"floating": "returned"})))
        }
        // Redo / Step Forward with nothing to step to leave the piece floating (and are refused).
        "edit.redo" | "history.stepForward" if !st.history.can_redo() => Ok(None),
        // Returning to a History state, or stepping forward to one, puts the piece back too (it
        // never reached the document), and then moves the history: dropping it first would add
        // a step and discard the redo states the step is heading for.
        "history.selectState" | "edit.redo" | "history.stepForward" => {
            st.floating = None;
            Ok(None)
        }
        _ if keeps_floating(id) => Ok(None),
        _ => drop_floating(s).map(|_| None),
    }
}

/// The `before_command` hook. A command that may not run leaves a floating selection floating
/// (#13169): it is refused before the piece drops, without a History step (dispatch checks one
/// that may run again once the piece has dropped, on the pixels and selection it will change).
/// Then [`before_command`]: the piece drops before any other command, and Undo puts it back.
pub(crate) fn before_dispatch(s: &mut Session, id: &str, spec: &CommandSpec, params: &Value) -> Result<Option<Value>> {
    // Artboard from Group run on a layer it doesn't convert (or one not there) changes nothing, so the piece stays (#14560).
    if id == "layer.new.artboardFromGroup" && crate::artboard_cmds::from_group_does_nothing(s, params) {
        return Ok(None);
    }
    // Load Selection of a group's transparency (not an artboard's) loads nothing, so the piece stays (#17050).
    if id == "select.loadSelection" && drops_for(s, id) && crate::channel_cmds::loads_nothing(s, params) {
        return Ok(None);
    }
    // Load Default Type Styles that loads nothing (Cancel for both kinds, no saved styles) leaves the piece too (#28285).
    if id == "type.loadDefaultTypeStyles" && drops_for(s, id) && matches!(crate::type_extra_cmds::default_styles_load_changes(s, params), Ok(false)) {
        return Ok(None);
    }
    // A pattern drop the session's authorization refuses leaves the piece floating, whichever layer the drop would edit.
    crate::presets::patterns::authorize_drop(s, id, params)?;
    // A pattern dropped outside the canvas changes nothing, nor does a drop point that is refused, so the piece stays (#31572).
    if crate::presets::patterns::drop_does_nothing(s, id, params) {
        return Ok(None);
    }
    // Arrange Slice with the slice already at that end changes nothing, so the piece stays too.
    if crate::slice_cmds::arrange_does_nothing(s, id, params) {
        return Ok(None);
    }
    // Clear Smart Filters on a smart object with Lock All changes nothing and adds no History step, so the piece stays.
    if crate::smart_cmds::clear_does_nothing(s, id, params) {
        return Ok(None);
    }
    // The next gradient preset on a layer it does not change leaves the piece floating too; a pixel lock refuses first.
    // A call that does change it takes the step planned here, after the drop (which is a History state of its own).
    if id == crate::presets::gradients::NEXT_PRESET {
        let drops = drops_for(s, id);
        if !crate::presets::gradients::plan_next_preset_before_drop(s, params, drops)? && drops {
            return Ok(None);
        }
    }
    if drops_for(s, id) {
        let run_params = s.admit(id, spec, params)?;
        crate::type_dynamic_cmds::check_release(s, id, &run_params)?;
    }
    before_command(s, id)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "select.float",
            label: "Float Selection",
            menu: &[],
            shortcut: None,
            params: r##"{"dx":px=0,"dy":px=0,"copy":bool=false,"stepName":string="Move" (History name of the step that drops the piece; blank or over 64 characters falls back to Move),"target":"pixels"|"mask"="pixels" (mask: float the selected part of the layer's mask, the hole takes the background colour)} → {layer, offset} (cuts the selected pixels of the active layer into a floating piece the first time, or with copy leaves them and floats a duplicate; on the Background the hole takes the background colour; then moves it by whole pixels; dropped by select.drop or any other command, put back by edit.undo; an error when the selection covers only transparent pixels of the layer)"##,
            enabled: can_float,
            journal: true,
            run: float,
        },
        CommandSpec {
            id: "select.drop",
            label: "Drop Floating Selection",
            menu: &[],
            shortcut: None,
            params: r##"{} → {dropped, offset} (drops the floating piece into its layer and moves the selection with it, shrunk to the moved pixels: the selection limited to where the layer has pixels, as in Photoshop; a mask, or a piece with nothing cut from the layer's stored pixels, keeps the selection's shape; one history step)"##,
            enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document".into()),
            journal: true,
            run: |s, _| drop_floating(s),
        },
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "move_lock_pixels_selection_tests.rs"]
mod move_lock_pixels_selection_tests;
