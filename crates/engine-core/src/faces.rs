//! The faces in a document or a surface, from [`photocraft_algo::faces`], with the memory they take
//! checked first. `image.detectFaces` and Liquify's Face Reshape read faces through here.

use photocraft_algo::faces::{self, Face};
use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{EngineError, Result};

/// Faces scoring below this are left out unless asked for (libfacedetection's own threshold for a
/// reliable face).
pub const MIN_SCORE: f32 = 0.5;

/// Why there are no faces in the browser build (see [`photocraft_algo::faces`]).
pub const UNAVAILABLE: &str = "face detection isn't available in the browser version of PhotoCraft; use the desktop app";

/// What the buffers are for, in the messages that refuse them.
const PURPOSE: &str = "face detection";

/// Bytes per pixel of the straight RGBA `f32` the detector reads.
const BYTES_PER_PX: u64 = 16;

/// The faces in `px` (`area`'s straight RGBA), best first, in document pixels.
fn detect(px: &[[f32; 4]], area: Rect, min_score: f32) -> Result<Vec<Face>> {
    if !faces::AVAILABLE {
        return Err(EngineError::Other(UNAVAILABLE.into()));
    }
    let found =
        faces::detect(px, area.width() as usize, area.height() as usize, min_score).ok_or_else(|| EngineError::Other("face detection failed".into()))?;
    let (x0, y0) = (area.x0 as f32, area.y0 as f32);
    Ok(found
        .into_iter()
        .map(|f| Face { rect: [f.rect[0] + x0, f.rect[1] + y0, f.rect[2], f.rect[3]], landmarks: f.landmarks.map(|[x, y]| [x + x0, y + y0]), ..f })
        .collect())
}

/// The faces in `surf` over `area`, best first, in document pixels.
pub fn in_surface(surf: &Surface, area: Rect, min_score: f32) -> Result<Vec<Face>> {
    // The whole area is held as straight RGBA f32, however few tiles the surface stores: an area
    // past the working budget is refused before it is allocated.
    crate::allocation::check_dense(area, BYTES_PER_PX, PURPOSE)?;
    let mut px = crate::allocation::filled(area.width() as usize * area.height() as usize, [0.0f32; 4], PURPOSE)?;
    surf.read_rgba_into(area, &mut px);
    detect(&px, area, min_score)
}

/// The faces in `doc`, best first: in the composite, or in the active layer's pixels when
/// `all_layers` is off. Coordinates are document pixels.
pub fn in_document(doc: &Document, active: Option<LayerId>, all_layers: bool, min_score: f32) -> Result<Vec<Face>> {
    let area = doc.bounds();
    match active.and_then(|id| doc.layer(id)).and_then(|l| l.surface()).filter(|_| !all_layers) {
        Some(surf) => in_surface(surf, area, min_score),
        None => {
            crate::allocation::check_dense(area, BYTES_PER_PX, PURPOSE)?;
            detect(&photocraft_compose::render(doc, area).into_px(), area, min_score)
        }
    }
}

#[cfg(test)]
mod tests {
    use photocraft_color::PixelFormat;

    use super::*;

    #[test]
    fn an_area_past_the_working_budget_is_refused_before_it_is_allocated() {
        // The largest canvas, an empty surface: 1.3 TB of RGBA f32 for nothing.
        let e = in_surface(&Surface::new(PixelFormat::RGBA8), Rect::new(0, 0, 300_000, 300_000), MIN_SCORE).unwrap_err();
        assert!(e.to_string().contains("face detection would need"), "{e}");
    }
}
