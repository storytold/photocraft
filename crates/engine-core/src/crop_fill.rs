//! The Crop tool's Fill: Content-Aware Fill (#3823). After a rotated crop or one that extends past
//! the canvas, the area the original image doesn't cover (the corners a rotation uncovers, the
//! strips an extension adds) is filled from its surroundings instead of holding the background
//! colour or transparency.
//!
//! Which layer: the active pixel layer alone, sampled from its own pixels; the Background keeps the
//! background colour the crop gave its new area (#28485). The Background is synthesised when it is
//! the active layer, and in the unmeasured cases (a hidden, locked, nonpixel or empty active layer),
//! which retain the Background-else-active target. An eligible active layer that is translucent,
//! blended, masked, clipped, has Blend If, excluded channels, layer effects or advanced blending
//! options, or sits in a frame or an artboard is unmeasured too: the Background is filled as well as
//! that layer. With Delete Cropped Pixels off the crop has made the Background a normal layer,
//! "Layer 0", before the fill: the same layers are synthesised, and a Layer 0 that isn't stays
//! transparent in its new area (#28487). Without a Background the active layer, whatever its look,
//! is sampled from its own pixels too, with Delete Cropped Pixels on or off (#28486). Other layers
//! keep their transparency, as after a plain crop, and a fill that would add only transparency is
//! left out: that is a plain crop. A piece whose nearest pixels are too far away to sample within
//! [`MAX_WIDENED_SAMPLE_BYTES`] is left out too without a Background; with a Layer 0, that layer is
//! then synthesised as well.
//! A layer whose own pixels are all fully opaque or fully transparent is extended with fully opaque
//! ones (#28489).
//! Each connected piece of the
//! uncovered area (each corner, each edge strip) is filled on its own, with Photoshop's sampling
//! window around that piece, and only pixels the image covers are sampled.
//!
//! Pixels an earlier crop with Delete Cropped Pixels off hid past the canvas edges are still the
//! layer's. Under a turned frame they count as covered, so they are kept (and sampled) rather than
//! filled over; a straight crop fills all of the area past the old canvas, them included, as
//! Photoshop does (#8060).

use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use rayon::prelude::*;

use crate::{EngineError, Result};

/// Seed for the patch search, so a crop fills the same way every time.
const SEED: u64 = 1;

/// The largest canvas (pixels) the uncovered area is worked out for: the Content-Aware window cap.
const MAX_PIXELS: u64 = 400_000_000;

/// Limit for the dense native-float input read when reaching beyond the normal sampling window.
const MAX_WIDENED_SAMPLE_BYTES: usize = 512 << 20;

/// Where the cropped canvas came from in the original document.
#[derive(Clone, Debug)]
pub(crate) struct Coverage {
    /// Cropped canvas → original document: `[a, b, c, d, e, f]` with
    /// `x = a·u + b·v + e`, `y = c·u + d·v + f`.
    pub map: [f64; 6],
    /// The original canvas size (px).
    pub width: f64,
    pub height: f64,
    /// Whether the map rotates (its resampled edge is antialiased against the background colour).
    pub rotated: bool,
    /// Each candidate target's pixels before a turned crop (original document px), set by
    /// [`Coverage::holding`]: where they lie past the old canvas they are hidden image, not
    /// uncovered area. A straight crop has none: Photoshop fills over hidden pixels there.
    pub held: Option<Vec<(LayerId, Surface)>>,
}

impl Coverage {
    /// How far (px) turning a layer can spread a pixel.
    const RESAMPLED: f64 = 3.0;

    /// An unrotated crop to `r` (original document px).
    pub fn crop(r: Rect, width: u32, height: u32) -> Self {
        Coverage { map: [1.0, 0.0, 0.0, 1.0, f64::from(r.x0), f64::from(r.y0)], width: f64::from(width), height: f64::from(height), rotated: false, held: None }
    }

    /// Takes the pixels of the layers the fill may go to from `doc` before a turned crop (the
    /// surfaces are shared, not copied), so hidden pixels past the old canvas count as covered.
    pub fn holding(mut self, doc: &Document, active: Option<LayerId>) -> Self {
        self.held = Some(
            target_layer(doc, active, None)
                .ok()
                .into_iter()
                .chain(active_target(doc, active))
                .filter_map(|id| doc.layer(id).and_then(|l| l.surface()).map(|surface| (id, surface.clone())))
                .collect(),
        );
        self
    }

    /// Whether the cropped canvas's pixel (u, v) is the original image's: its centre maps inside
    /// the original canvas by at least half the pixel's projected size (exact for an unrotated
    /// crop); a rotated crop also refills the one-pixel antialiased edge, which the resampling
    /// blended with the background colour.
    fn covered(&self, u: i32, v: i32, margin: f64, held: Option<&Surface>) -> bool {
        let [a, b, c, d, e, f] = self.map;
        let (cu, cv) = (f64::from(u) + 0.5, f64::from(v) + 0.5);
        let (x, y) = (a * cu + b * cv + e, c * cu + d * cv + f);
        (x >= margin && y >= margin && x <= self.width - margin && y <= self.height - margin) || Self::holds(held, x, y)
    }

    /// Whether the layer held an image pixel at original document point (x, y) past the canvas
    /// (#8060): mostly opaque there and one pixel around it too (the turned edge is blended with
    /// the background colour, as at the canvas edge). Without an alpha channel
    /// hidden pixels can't be told from empty ones: nothing is held.
    fn holds(held: Option<&Surface>, x: f64, y: f64) -> bool {
        let Some(surf) = held else { return false };
        let format = surf.format();
        if !(format.alpha && x.is_finite() && y.is_finite()) {
            return false;
        }
        let a = surf.channels().saturating_sub(1);
        let at = |x: f64, y: f64| {
            let (fx, fy) = (x.floor(), y.floor());
            let limit = f64::from(i32::MAX);
            fx.abs() < limit && fy.abs() < limit && surf.sample_channel(fx as i32, fy as i32, a) > 0.5
        };
        const ROUND: [(f64, f64); 5] = [(0.0, 0.0), (-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)];
        ROUND.iter().all(|&(dx, dy)| at(x + dx, y + dy))
    }

    /// The bounds of the cropped `canvas` in the original document (px), widened by
    /// [`Coverage::RESAMPLED`].
    fn frame_bounds(&self, canvas: Rect) -> Rect {
        let [a, b, c, d, e, f] = self.map;
        let corners = [(canvas.x0, canvas.y0), (canvas.x1, canvas.y0), (canvas.x0, canvas.y1), (canvas.x1, canvas.y1)].map(|(u, v)| {
            let (u, v) = (f64::from(u), f64::from(v));
            (a * u + b * v + e, c * u + d * v + f)
        });
        let low = |pick: fn(&(f64, f64)) -> f64| (corners.iter().map(pick).fold(f64::INFINITY, f64::min) - Self::RESAMPLED).floor() as i32;
        let high = |pick: fn(&(f64, f64)) -> f64| (corners.iter().map(pick).fold(f64::NEG_INFINITY, f64::max) + Self::RESAMPLED).ceil() as i32;
        Rect::new(low(|p| p.0), low(|p| p.1), high(|p| p.0), high(|p| p.1))
    }

    /// The original document's pixels of row `y` that reach the cropped `canvas`, from the first x up
    /// to (not including) the second: their centres map inside, or no more than
    /// [`Coverage::RESAMPLED`] outside. The map only turns and moves.
    fn frame_row(&self, y: i32, canvas: Rect) -> (i32, i32) {
        let [a, b, c, d, e, f] = self.map;
        let dy = f64::from(y) + 0.5 - f;
        let m = Self::RESAMPLED;
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        // Along the row each canvas coordinate is `slope * (x + 0.5 - e) + at`.
        for (slope, at, from, to) in [(a, c * dy, canvas.x0, canvas.x1), (b, d * dy, canvas.y0, canvas.y1)] {
            let (from, to) = (f64::from(from) - m - at, f64::from(to) + m - at);
            if slope.abs() > 1e-9 {
                let (p, q) = (from / slope, to / slope);
                (low, high) = (low.max(p.min(q)), high.min(p.max(q)));
            } else if from > 0.0 || to < 0.0 {
                return (0, 0);
            }
        }
        ((low + e - 0.5).ceil() as i32, ((high + e - 0.5).floor() + 1.0) as i32)
    }

    fn margin(&self) -> f64 {
        let [a, b, ..] = self.map;
        0.5 * (a.abs() + b.abs()) + if self.rotated { 1.0 } else { 0.0 }
    }
}

/// Labels of the uncovered pixels: 0 covered, `UNLABELLED` uncovered before labelling, else the
/// component number (1-based).
const UNLABELLED: u32 = u32::MAX;

/// What [`fill_layer`] did with its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Filled,
    /// Filled, except pieces whose nearest pixels are too far away to sample: those are left as they were.
    PartlyFilled,
    /// The target's image covers the whole canvas.
    NothingUncovered,
    /// The target has no visible pixels inside the crop to sample; it is left as it was.
    NoDonor,
}

impl Outcome {
    fn filled(self) -> bool {
        matches!(self, Outcome::Filled | Outcome::PartlyFilled)
    }
}

/// How [`fill_layer`] fills [`active_target`]'s layer: from its own pixels, not its transparent area.
#[derive(Clone, Copy, Debug)]
struct OwnPixels {
    /// The bytes it may read to reach pixels beyond the normal sampling window.
    widened_cap: usize,
    /// Whether [`background_below`] can take the fill instead.
    below: bool,
}

/// Fills the area of the cropped `doc` that `cov` says the original image doesn't cover (see the
/// module docs). Nothing uncovered: nothing changes. Errors leave `doc` to be rolled back by the
/// caller's history step. `layer_0` is the Background the crop made a normal layer, if it did.
/// Returns whether any uncovered pixels were filled, for the history name.
pub(crate) fn fill_uncovered(doc: &mut Document, active: Option<LayerId>, cov: &Coverage, layer_0: Option<LayerId>) -> Result<bool> {
    fill_uncovered_within(doc, active, cov, layer_0, MAX_WIDENED_SAMPLE_BYTES)
}

/// [`fill_uncovered`] with `widened_cap` bytes for a sampling window beyond the normal one.
fn fill_uncovered_within(doc: &mut Document, active: Option<LayerId>, cov: &Coverage, layer_0: Option<LayerId>, widened_cap: usize) -> Result<bool> {
    if let Some(id) = active_target(doc, active) {
        let below = background_below(doc, id, layer_0);
        let own = Some(OwnPixels { widened_cap, below });
        if below && !measured_look(doc, id) {
            // Not a plain look: unmeasured, so as before the Background is filled and the active
            // layer too, and the Background's continued image shows where the layer's doesn't.
            let background = fill_layer(doc, target_layer(doc, active, layer_0), cov, None)?.filled();
            let own = fill_layer(doc, Ok(id), cov, own)?.filled();
            return Ok(background || own);
        }
        match fill_layer(doc, Ok(id), cov, own)? {
            Outcome::Filled => return Ok(true),
            Outcome::NothingUncovered => return Ok(false),
            // Without a Background or Layer 0 the fallback is the same layer, whose transparency is all
            // that is left to sample: a plain crop.
            Outcome::NoDonor if !below => return Ok(false),
            Outcome::PartlyFilled if !below => return Ok(true),
            Outcome::NoDonor => {}
            // Layer 0 shows its continued image where the active layer couldn't be filled.
            Outcome::PartlyFilled => {
                fill_layer(doc, target_layer(doc, active, layer_0), cov, None)?;
                return Ok(true);
            }
        }
    }
    let target = target_layer(doc, active, layer_0);
    Ok(fill_layer(doc, target, cov, None)?.filled())
}

/// Fills the uncovered area of one layer. `own`: the target is [`active_target`]'s.
fn fill_layer(doc: &mut Document, id: Result<LayerId>, cov: &Coverage, own: Option<OwnPixels>) -> Result<Outcome> {
    let own_pixels = own.is_some();
    let has_background = doc.background().is_some();
    let canvas = doc.bounds();
    let (w, h) = (canvas.width(), canvas.height());
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(EngineError::Other(format!("the {w} x {h} crop is too large for Content-Aware fill")));
    }
    let (w, h) = (w as usize, h as usize);
    let len = w.checked_mul(h).ok_or_else(|| EngineError::Other("the crop is too large for Content-Aware fill".into()))?;
    if len == 0 {
        return Ok(Outcome::NothingUncovered);
    }
    let margin = cov.margin();
    let held = id.as_ref().ok().and_then(|id| cov.held.as_ref()?.iter().find(|(held_id, _)| held_id == id).map(|(_, surface)| surface));
    let mut labels = crate::allocation::filled(len, 0u32, "Content-Aware crop fill")?;
    labels.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, l) in row.iter_mut().enumerate() {
            if !cov.covered(x as i32, y as i32, margin, held) {
                *l = UNLABELLED;
            }
        }
    });
    if !labels.contains(&UNLABELLED) {
        return Ok(Outcome::NothingUncovered);
    }
    if !labels.contains(&0) {
        return if own.is_some_and(|own| own.below) {
            Ok(Outcome::NoDonor)
        } else {
            Err(EngineError::Other("Content-Aware fill needs some of the image inside the crop to sample from".into()))
        };
    }
    // Resolve an absent target only after the no-fill/sample checks, preserving the legacy path.
    let id = id?;
    let surf = doc.layer(id).and_then(|l| l.surface()).ok_or_else(|| EngineError::Other("Content-Aware fill needs a pixel layer".into()))?;
    let n = surf.format().channels().max(1);
    let has_alpha = surf.format().alpha;
    let has_pixel = |x, y| !has_alpha || surf.sample_channel(x, y, n - 1) > 0.0;
    // A default pixel that isn't clear shows everywhere no tile differs from it, so every pixel can donate.
    let donor_bounds = own_pixels.then(|| if has_alpha && surf.default_is_clear() { surf.content_bounds().intersect(&canvas) } else { canvas });
    // An active layer without covered pixels of its own to sample leaves the fill to the Background.
    // This check does not absorb errors from synthesis or allocation.
    if donor_bounds.is_some_and(|bounds| {
        !contains_donor(bounds, |x, y| {
            let at = usize::try_from(y).ok().and_then(|y| y.checked_mul(w)).zip(usize::try_from(x).ok()).and_then(|(r, x)| r.checked_add(x));
            at.and_then(|i| labels.get(i)) == Some(&0) && has_pixel(x, y)
        })
    }) {
        return Ok(Outcome::NoDonor);
    }
    let pieces = label_components(&mut labels, w, h)?;
    let label = |x: i32, y: i32| -> u32 {
        if x < 0 || y < 0 {
            return 0;
        }
        (y as usize).checked_mul(w).and_then(|i| i.checked_add(x as usize)).and_then(|i| labels.get(i)).copied().unwrap_or(0)
    };
    // Only fully opaque and fully transparent pixels of its own inside the frame: the extension is
    // opaque (#28489). A turned crop antialiases the layer's edges, so its pixels before the turn
    // decide. A layer that covers the old canvas is left out: its fill is opaque anyway.
    let opaque = own_pixels
        && has_alpha
        && any_alpha(surf, canvas, |x, y, a| a < 1.0 && label(x, y) == 0)
        && match held {
            Some(original) => {
                let frame = cov.frame_bounds(canvas);
                let area = if original.default_is_clear() { original.content_bounds().intersect(&frame) } else { frame };
                let alpha = original.channels().saturating_sub(1);
                // Row by row inside the frame: its bounds can be far larger than a narrow turned frame.
                !(area.y0..area.y1).into_par_iter().any(|y| {
                    let (x0, x1) = cov.frame_row(y, canvas);
                    (x0.max(area.x0)..x1.min(area.x1)).any(|x| is_soft(original.sample_channel(x, y, alpha)))
                })
            }
            None => !any_alpha(surf, canvas, |x, y, a| is_soft(a) && label(x, y) == 0),
        };
    let mut options = crate::content_sampling::content_aware_options(true, SEED);
    if opaque {
        // Colour adaptation leaves the alpha alone, and the fallback for a layer too small to copy
        // patches from doesn't mix in its transparent surroundings.
        options.alpha_channel = Some(n - 1);
    }
    let fill_piece = |(k, bounds): (usize, &Rect)| -> Result<Option<(Rect, Vec<f32>, bool)>> {
        let k = k as u32 + 1;
        // A partial active layer can have no donor near a distant turned corner. Only the
        // active target may widen its sampling envelope; its hole and output stay unchanged.
        let usable = |x, y| label(x, y) == 0 && (!own_pixels || has_pixel(x, y));
        let sampling_bounds = if let Some((donor_bounds, own)) = donor_bounds.zip(own) {
            let window = crate::content_sampling::sampling_window(*bounds, canvas).intersect(&donor_bounds);
            if contains_donor(window, usable) {
                *bounds
            } else if let Some(widened) = widened_sampling_bounds(*bounds, donor_bounds, canvas, n, own.widened_cap) {
                widened
            } else if has_background {
                return Err(EngineError::Other("the expanded Content-Aware crop sampling window is too large".into()));
            } else {
                // Without a Background the piece stays as the plain crop left it.
                return Ok(None);
            }
        } else {
            *bounds
        };
        let (window, px) = crate::content_sampling::content_aware_native_with_options(
            surf,
            sampling_bounds,
            canvas,
            &options,
            |x, y| label(x, y) == k,
            // A partial active layer (EdgeHalf in #10868) must extend its own image, not
            // sample its empty canvas rows into the new strip. Keep legacy sampling intact.
            usable,
        )?;
        // The piece's bounds, its pixels from the fill and the rest as they were.
        let mut out = crate::allocation::read_region(surf, *bounds, "Content-Aware crop output")?;
        let mut visible = false;
        let ww = window.width() as usize;
        for y in bounds.y0..bounds.y1 {
            for x in bounds.x0..bounds.x1 {
                if label(x, y) != k || !window.contains(x, y) {
                    continue;
                }
                let src = ((y - window.y0) as usize * ww + (x - window.x0) as usize) * n;
                let dst = ((y - bounds.y0) as usize * bounds.width() as usize + (x - bounds.x0) as usize) * n;
                if let (Some(s), Some(d)) = (px.get(src..src + n), out.get_mut(dst..dst + n)) {
                    d.copy_from_slice(s);
                    // Copies of a turned layer's antialiased edge are opaque too.
                    if opaque && let Some(a) = d.last_mut() {
                        *a = 1.0;
                    }
                    visible |= !has_alpha || s.last().is_some_and(|a| *a > 0.0);
                }
            }
        }
        Ok(Some((*bounds, out, visible)))
    };
    let filled: Vec<Option<(Rect, Vec<f32>, bool)>> = if own_pixels {
        // A fallback window can span the canvas: keep only one active-target window live.
        pieces.iter().enumerate().map(fill_piece).collect::<Result<_>>()?
    } else {
        pieces.par_iter().enumerate().map(fill_piece).collect::<Result<_>>()?
    };
    // Synthesised from transparency alone: writing it would only erase pixels hidden past the canvas.
    if !filled.iter().flatten().any(|(_, _, visible)| *visible) {
        return Ok(Outcome::NoDonor);
    }
    let surf = doc.layer_mut(id).and_then(|l| l.surface_mut()).ok_or_else(|| EngineError::Other("Content-Aware fill needs a pixel layer".into()))?;
    let outcome = if filled.iter().any(Option::is_none) { Outcome::PartlyFilled } else { Outcome::Filled };
    for (r, px, _) in filled.into_iter().flatten() {
        surf.write_region(r, &px);
    }
    Ok(outcome)
}

/// Whether an alpha value is partly transparent.
fn is_soft(a: f32) -> bool {
    a > 0.0 && a < 1.0
}

/// Whether a pixel of `surf` in `area` passes `test`, given its place and alpha. The surface has
/// alpha.
fn any_alpha(surf: &Surface, area: Rect, test: impl Fn(i32, i32, f32) -> bool + Sync) -> bool {
    let a = surf.channels().saturating_sub(1);
    (area.y0..area.y1).into_par_iter().any(|y| (area.x0..area.x1).any(|x| test(x, y, surf.sample_channel(x, y, a))))
}

/// Checks the candidate rectangle for a covered pixel that passes the target's donor policy.
fn contains_donor(bounds: Rect, usable: impl Fn(i32, i32) -> bool) -> bool {
    (bounds.y0..bounds.y1).any(|y| (bounds.x0..bounds.x1).any(|x| usable(x, y)))
}

/// Widens the sampling envelope to include distant donors, after pricing the actual float read:
/// `None` when that is more than `cap` bytes.
fn widened_sampling_bounds(piece: Rect, donors: Rect, canvas: Rect, channels: usize, cap: usize) -> Option<Rect> {
    let expanded = piece.union(&donors);
    let window = crate::content_sampling::sampling_window(expanded, canvas);
    let bytes = (window.width() as usize)
        .checked_mul(window.height() as usize)
        .and_then(|pixels| pixels.checked_mul(channels))
        .and_then(|samples| samples.checked_mul(std::mem::size_of::<f32>()));
    bytes.is_some_and(|bytes| bytes <= cap).then_some(expanded)
}

/// Whether a straight crop to `r` (original document px) must stay a plain crop: it grows the canvas
/// past one edge, and a layer the fill doesn't go to has content past the canvas inside the area
/// that adds. Photoshop then synthesises nothing and names the step "Crop", whatever the layer's
/// kind; content past the canvas elsewhere keeps the fill (#17689). The fill targets' own hidden
/// pixels are filled over instead (#8060). A frame growing on several sides keeps the fill: that
/// case wasn't measured. `layer_0`: as for [`fill_uncovered`].
pub(crate) fn hidden_content_in_added_area(doc: &Document, active: Option<LayerId>, r: Rect, layer_0: Option<LayerId>) -> bool {
    let canvas = doc.bounds();
    let added = match [r.x0 < canvas.x0, r.y0 < canvas.y0, r.x1 > canvas.x1, r.y1 > canvas.y1] {
        [true, false, false, false] => Rect::new(r.x0, r.y0, canvas.x0.min(r.x1), r.y1),
        [false, true, false, false] => Rect::new(r.x0, r.y0, r.x1, canvas.y0.min(r.y1)),
        [false, false, true, false] => Rect::new(canvas.x1.max(r.x0), r.y0, r.x1, r.y1),
        [false, false, false, true] => Rect::new(r.x0, canvas.y1.max(r.y0), r.x1, r.y1),
        _ => return false,
    };
    // The layers `fill_uncovered` fills: the active layer when it has pixels to sample, else the
    // Background; both when the active layer's look wasn't measured. In that unmeasured fallback the
    // active layer's own hidden pixels still don't count as another layer's, as before. Without a
    // Background or Layer 0 both are the active layer, so its pixels needn't be looked through.
    let own = active_target(doc, active);
    let samples_own = own.is_some_and(|id| background_below(doc, id, layer_0) && measured_look(doc, id))
        && own.and_then(|id| doc.layer(id)?.surface()).is_some_and(|surf| has_pixels_in(surf, canvas.intersect(&r)));
    let filled = [own, if samples_own { None } else { target_layer(doc, active, layer_0).ok() }];
    let sample = doc.pixel_format().sample;
    let paints = photocraft_compose::shape_paint::ShapePaints::new(doc);
    doc.walk().into_iter().any(|(_, _, layer)| {
        !matches!(layer.content, photocraft_doc::LayerContent::Group(_))
            && !filled.contains(&Some(layer.id))
            && crate::damage::align_bounds_with(layer, doc, &paints, sample).is_some_and(|bounds| !bounds.intersect(&added).is_empty())
    })
}

/// Whether `surf` has a pixel that isn't fully transparent inside `area`: what [`fill_layer`] can
/// sample of an active layer after a straight crop whose covered area is `area`.
fn has_pixels_in(surf: &Surface, area: Rect) -> bool {
    let format = surf.format();
    if !format.alpha {
        return !area.is_empty();
    }
    let a = surf.channels().saturating_sub(1);
    let shows = |x, y| surf.sample_channel(x, y, a) > 0.0;
    if !surf.default_is_clear() {
        // The default pixel shows too, also where no tile differs from it (content_bounds is then
        // empty), so the whole area is scanned and the scan ends at the first pixel that shows.
        return contains_donor(area, shows);
    }
    let bounds = surf.content_bounds().intersect(&area);
    // Only the stored tiles: the gap between far-apart pixels can be the whole canvas, and this
    // runs before the fill's size limit.
    surf.tiles().any(|(c, _)| contains_donor(c.rect().intersect(&bounds), shows))
}

/// The active pixel layer the fill synthesises from its own pixels: above a Background, instead of
/// it (or as well as it, unless the layer has [`measured_look`]); without a Background (#28486), or
/// after the crop unlocked it (#28487), the same. Only an editable one: ancestor visibility and locks
/// count too, and all unmeasured cases are [`target_layer`]'s. A generative layer is left out, as a
/// smart object is:
/// its variations would not keep the fill (#17243).
fn active_target(doc: &Document, active: Option<LayerId>) -> Option<LayerId> {
    let id = active?;
    if doc.background().is_some_and(|background| background.id == id) {
        return None;
    }
    let path = doc.path_of(id)?;
    let layer = doc.layer_at(&path)?;
    (matches!(layer.content, photocraft_doc::LayerContent::Raster(_)) && layer.generative.is_none() && doc.shown_at(&path) && !doc.locks_at(&path).any())
        .then_some(id)
}

/// Whether the Background, or the Layer 0 the crop made of it, is there besides the layer `id`.
fn background_below(doc: &Document, id: LayerId, layer_0: Option<LayerId>) -> bool {
    doc.background().map(|l| l.id).or(layer_0).is_some_and(|background| background != id)
}

/// Whether the active layer `id` shows its pixels plainly, the look measured for the active-only
/// fill: opacity and fill opacity 1, blend mode Normal, no layer mask and no vector mask, not
/// clipped to the layer below, no Blend If range that hides pixels, no channel left out of
/// blending, no layer effects, default advanced blending options, and no frame or artboard to
/// clip it. The groups around it count too (a group's own blend may be pass-through). Any other
/// look keeps the fill on the Background as well.
fn measured_look(doc: &Document, id: LayerId) -> bool {
    let Some(path) = doc.path_of(id) else { return false };
    (1..=path.len()).all(|n| {
        path.get(..n).and_then(|p| doc.layer_at(p)).is_some_and(|l| {
            let blend_ok = l.blend == photocraft_doc::BlendMode::Normal || (n < path.len() && l.blend == photocraft_doc::BlendMode::PassThrough);
            blend_ok
                && l.opacity >= 1.0
                && l.fill_opacity >= 1.0
                && l.mask.is_none()
                && l.vector_mask.is_none()
                && !l.clipped
                && l.blend_if.is_default()
                && l.excluded_channels == 0
                && !photocraft_compose::effects::has_effects(l)
                && l.advanced.is_default()
                && l.frame.is_none()
                && l.artboard().is_none()
        })
    })
}

/// The Background (`layer_0` once the crop unlocked it), else the active pixel layer. A generative target (the active layer, or a
/// generative layer that became the Background) is refused as a brush stroke is, until it is
/// rasterized: the fill would reach only the variation it shows, and showing that variation
/// again would take the fill back (#17243).
fn target_layer(doc: &Document, active: Option<LayerId>, layer_0: Option<LayerId>) -> Result<LayerId> {
    let target = match doc.background().map(|bg| bg.id).or(layer_0) {
        Some(id) => id,
        None => active
            .filter(|id| doc.layer(*id).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Raster(_))))
            .ok_or_else(|| EngineError::Other("Content-Aware crop fill needs a Background or an active pixel layer".into()))?,
    };
    if doc.layer(target).is_some_and(|l| l.generative.is_some()) {
        return Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into()));
    }
    Ok(target)
}

/// Numbers the 8-connected pieces of `UNLABELLED` pixels 1, 2, … and returns each one's bounds.
fn label_components(labels: &mut [u32], w: usize, h: usize) -> Result<Vec<Rect>> {
    let mut pieces: Vec<Rect> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..labels.len() {
        if labels.get(start) != Some(&UNLABELLED) {
            continue;
        }
        let k = u32::try_from(pieces.len() + 1).ok().filter(|k| *k < UNLABELLED).ok_or_else(|| EngineError::Other("too many uncovered areas".into()))?;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        if let Some(l) = labels.get_mut(start) {
            *l = k;
        }
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if (dx, dy) == (0, 0) || nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if let Some(l) = labels.get_mut(j)
                        && *l == UNLABELLED
                    {
                        *l = k;
                        stack.push(j);
                    }
                }
            }
        }
        pieces.push(Rect::new(x0 as i32, y0 as i32, x1 as i32 + 1, y1 as i32 + 1));
    }
    Ok(pieces)
}

#[cfg(test)]
#[path = "crop_content_aware_fallback_tests.rs"]
mod fallback_tests;

#[cfg(test)]
#[path = "crop_fill_background_colour_tests.rs"]
mod background_colour_tests;

#[cfg(test)]
#[path = "crop_fill_no_background_tests.rs"]
mod no_background_tests;

#[cfg(test)]
#[path = "crop_fill_opaque_tests.rs"]
mod opaque_tests;

#[cfg(test)]
#[path = "crop_fill_delete_off_tests.rs"]
mod delete_off_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_are_8_connected_with_their_bounds() {
        let (w, h) = (6, 4);
        let u = UNLABELLED;
        #[rustfmt::skip]
        let mut l = vec![
            u, 0, 0, 0, 0, u,
            0, u, 0, 0, 0, u,
            0, 0, 0, 0, 0, 0,
            0, 0, 0, u, u, 0,
        ];
        let pieces = label_components(&mut l, w, h).unwrap();
        assert_eq!(pieces, vec![Rect::new(0, 0, 2, 2), Rect::new(5, 0, 6, 2), Rect::new(3, 3, 5, 4)]);
        assert_eq!(l[7], 1);
        assert_eq!(l[11], 2);
        assert_eq!(l[22], 3);
    }

    #[test]
    fn unrotated_coverage_is_exact() {
        let c = Coverage::crop(Rect::new(-2, 0, 8, 4), 5, 4);
        let m = c.margin();
        assert!(!c.covered(1, 0, m, None), "x = -1");
        assert!(c.covered(2, 0, m, None), "x = 0");
        assert!(c.covered(6, 0, m, None), "x = 4");
        assert!(!c.covered(7, 0, m, None), "x = 5");
    }

    /// The active layer takes the fill from the Background only as a visible, unlocked pixel layer
    /// with visible, unlocked ancestors: each unmeasured state keeps the Background. Every state
    /// here is a pure function of the layer tree; `background_colour_tests` and `delete_off_tests`
    /// run a few of them through `image.crop`.
    #[test]
    fn only_a_visible_unlocked_active_raster_takes_the_fill() {
        use photocraft_doc::{Layer, LayerContent, TextLayer};
        let mut s = crate::session();
        s.execute("file.new", serde_json::json!({"width": 8, "height": 8, "background": "white"})).unwrap();
        let base = (*s.active().unwrap().doc).clone();
        let fmt = base.pixel_format();
        let background = base.background().unwrap().id;
        // The active layer `layer`, at the root or inside a group that `ancestor` edits.
        let with = |layer: Layer, ancestor: Option<fn(&mut Layer)>| {
            let mut d = base.clone();
            let id = layer.id;
            match ancestor {
                None => d.layers.push(layer),
                Some(edit) => {
                    let mut group = Layer::group("Ancestor", vec![layer]);
                    edit(&mut group);
                    d.layers.push(group);
                }
            }
            (active_target(&d, Some(id)), id)
        };
        let (got, id) = with(Layer::raster("Active", fmt), None);
        assert_eq!(got, Some(id), "a visible, unlocked raster");
        let plain_group: fn(&mut Layer) = |_| {};
        let (got, id) = with(Layer::raster("Active", fmt), Some(plain_group));
        assert_eq!(got, Some(id), "inside a visible, unlocked group");
        let text = Layer::new("T", LayerContent::Text(TextLayer { text: "T".into(), ..Default::default() }));
        assert_eq!(with(text, None).0, None, "a type layer");
        // Its variations would not keep the fill (#17243).
        let mut generative = Layer::raster("Active", fmt);
        generative.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("a cloud", Vec::new())));
        assert_eq!(with(generative, None).0, None, "a generative layer");
        let mut hidden = Layer::raster("Active", fmt);
        hidden.visible = false;
        assert_eq!(with(hidden, None).0, None, "a hidden layer");
        for lock in ["all", "pixels", "transparency", "position", "artboard"] {
            let mut locked = Layer::raster("Active", fmt);
            assert!(locked.locks.set(lock, true));
            assert_eq!(with(locked, None).0, None, "lock {lock}");
        }
        let hidden_group: fn(&mut Layer) = |g| g.visible = false;
        assert_eq!(with(Layer::raster("Active", fmt), Some(hidden_group)).0, None, "a hidden ancestor");
        let locked_group: fn(&mut Layer) = |g| assert!(g.locks.set("pixels", true));
        assert_eq!(with(Layer::raster("Active", fmt), Some(locked_group)).0, None, "a locked ancestor");
        assert_eq!(active_target(&base, Some(background)), None, "the Background itself");
        assert_eq!(active_target(&base, None), None, "no active layer");
    }
}
