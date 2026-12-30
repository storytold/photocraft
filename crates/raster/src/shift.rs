//! [`Surface::translated`] in pieces: the target tiles of a shift by a whole number of pixels
//! that is not a whole number of tiles, each built from the source tiles it reads. The one-shot
//! call and [`TranslateSteps`] build every tile with the same code, so their results are equal.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use photocraft_geom::{Rect, TILE_SIZE, TileCoord};

use super::{Surface, Tile, UniformTiles, scratch};

/// What the target tiles of one shift share: the offset, the source's content bounds, rows of the
/// default pixel, which source tiles are one solid value, and the tiles already built.
pub(super) struct ShiftBuilder {
    dx: i32,
    dy: i32,
    content: Rect,
    bpp: usize,
    default_pixel: Box<[u8]>,
    /// One row of the default pixel, so the regions a shift vacates fill with bulk copies (empty
    /// when the default is zero: the tile starts zeroed).
    fill_row: Vec<u8>,
    /// One tile row of the default pixel, to compare a finished tile with a row at a time.
    default_row: Vec<u8>,
    pub(super) uniform: UniformTiles,
    /// Target tiles rebuilt from the same source tiles at the same offset are the same tile: a
    /// bundle can point thousands of tile references at one payload, and a move would otherwise
    /// copy it into a separate buffer for each.
    built: Mutex<HashMap<Vec<usize>, Option<Arc<Tile>>>>,
}

impl ShiftBuilder {
    /// A builder for shifting `src` by (`dx`, `dy`); `content` must hold every pixel of `src`
    /// that isn't the default one.
    pub(super) fn new(src: &Surface, dx: i32, dy: i32, content: Rect) -> Self {
        let bpp = src.format.bytes_per_pixel();
        let fill_row: Vec<u8> = if src.default_pixel.iter().any(|&b| b != 0) {
            let mut row = Vec::with_capacity(TILE_SIZE as usize * bpp);
            for _ in 0..TILE_SIZE {
                row.extend_from_slice(&src.default_pixel);
            }
            row
        } else {
            Vec::new()
        };
        Self {
            dx,
            dy,
            content,
            bpp,
            default_pixel: src.default_pixel.clone(),
            fill_row,
            default_row: src.default_pixel.repeat(TILE_SIZE.unsigned_abs() as usize),
            uniform: UniformTiles::default(),
            built: Mutex::default(),
        }
    }

    /// The source tiles that can hold content, in coordinate order.
    pub(super) fn sources(src: &Surface, content: Rect) -> impl Iterator<Item = (&TileCoord, &Arc<Tile>)> {
        src.tiles.iter().filter(move |(c, _)| !c.rect().intersect(&content).is_empty())
    }

    /// Notes whether source tile `t` is one solid value, so targets reading only such tiles share
    /// one tile.
    pub(super) fn scan(&mut self, t: &Arc<Tile>) {
        self.uniform.value_of(t, self.bpp);
    }

    /// The target tiles: every tile a source tile's pixels land on.
    pub(super) fn targets(&self, src: &Surface) -> BTreeSet<TileCoord> {
        let (dx, dy) = (self.dx, self.dy);
        let moved = self.content.translate(dx, dy);
        Self::sources(src, self.content).flat_map(|(c, _)| c.rect().translate(dx, dy).intersect(&moved).tiles()).collect()
    }

    /// Builds target tile `dc` of `src` shifted; `None` when it would hold only the default pixel.
    pub(super) fn build(&self, src: &Surface, dc: TileCoord) -> Option<(TileCoord, Arc<Tile>)> {
        let (dx, dy, content, bpp) = (self.dx, self.dy, self.content, self.bpp);
        let (fill_row, default_row, built, uniform) = (&self.fill_row, &self.default_row, &self.built, &self.uniform);
        let dr = dc.rect();
        let sr = dr.translate(dx.saturating_neg(), dy.saturating_neg());
        // Every pixel of the target comes from a source tile (none from the default pixel).
        // `sr` must be the exact preimage: an offset of `i32::MIN` saturates its negation.
        let covered = sr.width() == TILE_SIZE.unsigned_abs()
            && sr.height() == TILE_SIZE.unsigned_abs()
            && sr.translate(dx, dy) == dr
            && content.contains_rect(&sr)
            && sr.tiles().all(|sc| src.tiles.contains_key(&sc));
        if covered && let Some(shared) = uniform.window(src, sr) {
            // A tile of only the default pixel is left out, as `prune` would.
            let keep = shared.bytes().get(..bpp) != Some(&*self.default_pixel);
            return keep.then_some((dc, shared));
        }
        // The identities of the source tiles under a covered window (the offset is the same
        // for every target of this call).
        let memo_key: Option<Vec<usize>> = covered.then(|| sr.tiles().map(|sc| src.tiles.get(&sc).map_or(0, |t| Arc::as_ptr(t) as usize)).collect());
        if let Some(k) = &memo_key
            && let Some(hit) = built.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(k)
        {
            return hit.clone().map(|t| (dc, t));
        }

        let mut data = scratch::take_exact((TILE_SIZE * TILE_SIZE) as usize * bpp, 0u8);
        // Work in source coordinates, including when negating the offset would overflow i32.
        let side = i64::from(TILE_SIZE);
        let stride = TILE_SIZE as usize * bpp;
        let x0 = i64::from(dc.tx) * side - i64::from(dx);
        let y0 = i64::from(dc.ty) * side - i64::from(dy);
        let left = x0.max(i64::from(content.x0));
        let right = (x0 + side).min(i64::from(content.x1));
        let top = y0.max(i64::from(content.y0));
        let bottom = (y0 + side).min(i64::from(content.y1));
        if left >= right || top >= bottom {
            scratch::give(data);
            return None;
        }
        // Only fill vacated edges. A zero default is already in the scratch buffer.
        if !fill_row.is_empty() {
            let start = (left - x0) as usize * bpp;
            let end = (right - x0) as usize * bpp;
            for (i, row) in data.chunks_exact_mut(stride).enumerate() {
                if (top..bottom).contains(&(y0 + i as i64)) {
                    row[..start].copy_from_slice(&fill_row[..start]);
                    row[end..].copy_from_slice(&fill_row[end..]);
                } else {
                    row.copy_from_slice(fill_row);
                }
            }
        }
        // Each source tile supplies a rectangle. Hold its read guard once for all
        // those rows, and drop it before reading another tile, even a shared one (#7339).
        for ty in top.div_euclid(side)..=(bottom - 1).div_euclid(side) {
            let first = top.max(ty * side);
            let last = bottom.min((ty + 1) * side);
            for tx in left.div_euclid(side)..=(right - 1).div_euclid(side) {
                let x = left.max(tx * side);
                let len = (right.min((tx + 1) * side) - x) as usize * bpp;
                let column = (x - x0) as usize * bpp;
                let tile = src.tiles.get(&TileCoord::new(tx as i32, ty as i32)).map(|t| t.bytes());
                if tile.is_none() && fill_row.is_empty() {
                    continue;
                }
                for y in first..last {
                    let dst = (y - y0) as usize * stride + column;
                    let row = &mut data[dst..dst + len];
                    if let Some(bytes) = &tile {
                        let at = (y - ty * side) as usize * stride + (x - tx * side) as usize * bpp;
                        if let Some(span) = bytes.get(at..at + len) {
                            row.copy_from_slice(span);
                        }
                    } else {
                        row.copy_from_slice(&fill_row[..len]);
                    }
                }
            }
        }
        // A target that got only default pixels isn't stored, as `prune` would drop it. Checked
        // after the copy, a row at a time: a tile with content stops at its first such row.
        let finished = if data.chunks(default_row.len()).any(|row| row != default_row) {
            Some(Arc::new(Tile::from_vec(data)))
        } else {
            scratch::give(data);
            None
        };
        // Workers that missed the memo at the same time each built a copy: all of them take
        // the one stored first, so the targets share it however many threads raced.
        let finished = match memo_key {
            Some(k) => built.lock().unwrap_or_else(std::sync::PoisonError::into_inner).entry(k).or_insert(finished).clone(),
            None => finished,
        };
        finished.map(|t| (dc, t))
    }
}

/// A surface shifted by whole pixels, a bounded piece of work at a time: the same surface
/// [`Surface::translated`] returns, for a caller that must not block for the whole shift (the web
/// build has no threads). A unit of work is the scan of one source tile or the build of one
/// target tile, so a call of [`TranslateSteps::step`] that is asked to stop does no more than one.
pub struct TranslateSteps {
    src: Surface,
    builder: ShiftBuilder,
    /// The source tiles still to scan, then the target tiles still to build, both in coordinate
    /// order: the targets are the tiles the shifted source tiles land on, found as they are scanned.
    scan: std::vec::IntoIter<(TileCoord, Arc<Tile>)>,
    sources: usize,
    found: BTreeSet<TileCoord>,
    targets: Option<std::vec::IntoIter<TileCoord>>,
    built: usize,
    total_targets: usize,
    out: Surface,
    /// Set when the shift is by whole tiles, which needs no building.
    whole_tiles: bool,
    dx: i32,
    dy: i32,
    content: Rect,
}

impl TranslateSteps {
    /// Prepares to shift `src` by (`dx`, `dy`); `content` must hold every pixel of `src` that
    /// isn't the default one (`src.content_bounds()`, say), as for [`Surface::translated`].
    pub fn new(src: Surface, dx: i32, dy: i32, content: Rect) -> Self {
        let whole_tiles = dx % TILE_SIZE == 0 && dy % TILE_SIZE == 0;
        let builder = ShiftBuilder::new(&src, dx, dy, content);
        let tiles: Vec<(TileCoord, Arc<Tile>)> =
            if whole_tiles { Vec::new() } else { ShiftBuilder::sources(&src, content).map(|(c, t)| (*c, Arc::clone(t))).collect() };
        let out = Surface {
            generation: super::unassigned_generation(),
            known_solid_selection: None,
            format: src.format,
            default_pixel: src.default_pixel.clone(),
            tiles: Default::default(),
            shift: None,
        };
        Self {
            sources: tiles.len(),
            scan: tiles.into_iter(),
            builder,
            found: BTreeSet::new(),
            targets: None,
            built: 0,
            total_targets: 0,
            out,
            whole_tiles,
            dx,
            dy,
            content,
            src,
        }
    }

    /// How much of the shift is done, `0.0..=1.0`.
    pub fn progress(&self) -> f32 {
        let todo = self.scan.len() + self.targets.as_ref().map_or(0, ExactSizeIterator::len);
        let total = self.sources + self.total_targets;
        if total == 0 { 0.0 } else { (1.0 - todo as f32 / total as f32).clamp(0.0, 1.0) }
    }

    /// Does at least one unit of work, then goes on while `more()` returns true; `Some` with the
    /// shifted surface once the last tile is built.
    pub fn step(&mut self, more: &mut dyn FnMut() -> bool) -> Option<Surface> {
        if self.whole_tiles {
            return Some(self.src.translated(self.dx, self.dy, self.content));
        }
        loop {
            if self.targets.is_none() {
                match self.scan.next() {
                    Some((c, t)) => {
                        self.builder.scan(&t);
                        let moved = self.content.translate(self.dx, self.dy);
                        self.found.extend(c.rect().translate(self.dx, self.dy).intersect(&moved).tiles());
                    }
                    None => {
                        let list: Vec<TileCoord> = std::mem::take(&mut self.found).into_iter().collect();
                        self.total_targets = list.len();
                        self.targets = Some(list.into_iter());
                    }
                }
            } else if let Some(dc) = self.targets.as_mut().and_then(Iterator::next) {
                if let Some((c, t)) = self.builder.build(&self.src, dc) {
                    self.out.tiles.insert(c, t);
                }
                self.built += 1;
            } else {
                return Some(std::mem::replace(
                    &mut self.out,
                    Surface {
                        generation: super::unassigned_generation(),
                        known_solid_selection: None,
                        format: self.src.format,
                        default_pixel: self.src.default_pixel.clone(),
                        tiles: Default::default(),
                        shift: None,
                    },
                ));
            }
            if !more() {
                return None;
            }
        }
    }
}
