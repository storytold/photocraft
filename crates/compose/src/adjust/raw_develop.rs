//! RAW Develop adjustment layers (#1755): the RAW Develop Filter's pipeline on the composite below
//! the layer, one render tile at a time.
//!
//! A tile is developed as its part of a develop over the whole canvas, so the controls that depend
//! on where a pixel sits in the image (Vignette, Grain) line up across tiles. The controls that
//! measure the whole image or read neighbouring pixels ([`camera_raw::FRAME_CONTROLS`]) are left
//! out here: a tile does not hold what they need. The layer keeps them, and the commands that set
//! them say they are not applied yet.

use photocraft_algo::camera_raw::{self, CameraRaw, DevelopInputs, DevelopRegion};
use photocraft_color::convert::rgb_to_gray;
use photocraft_color::{ColorMode, SampleType};
use photocraft_geom::Rect;

use crate::Buffer;

/// `part` of `frame` as the develop's region of that frame; `None` when it is empty or leaves the frame.
fn region(frame: Rect, part: Rect) -> Option<DevelopRegion> {
    if part.is_empty() || !frame.contains_rect(&part) {
        return None;
    }
    let at = |v: i32, from: i32| usize::try_from(i64::from(v) - i64::from(from)).ok();
    Some(DevelopRegion {
        frame_size: [frame.width() as usize, frame.height() as usize],
        origin: [at(part.x0, frame.x0)?, at(part.y0, frame.y0)?],
        size: [part.width() as usize, part.height() as usize],
    })
}

/// Develops `buf` (straight RGBA, display-encoded) with `settings` as its part of a develop over
/// `frame` (the document's canvas; a buffer reaching past it develops over both). Alpha and fully
/// transparent pixels are kept; 32-bit documents (`depth` F32) are developed unclipped, as the
/// filter does. In a Grayscale document each developed pixel is reduced to grey, as the filter's
/// write to the document's grey surface does.
pub fn apply(settings: &CameraRaw, buf: &mut Buffer, frame: Rect, depth: Option<SampleType>, mode: ColorMode) {
    let mut local = camera_raw::region_local(settings);
    // A file can hold a size outside the documented range, and from -25 down the grain has no
    // cell to draw in, which would leave the whole develop out.
    local.grain_size = local.grain_size.clamp(0.0, 100.0);
    if local.is_identity() || buf.rect.is_empty() {
        return;
    }
    let frame = if frame.contains_rect(&buf.rect) { frame } else { frame.union(&buf.rect) };
    let Some(part) = region(frame, buf.rect) else { return };
    if part.size[0].checked_mul(part.size[1]) != Some(buf.px.len()) {
        return;
    }
    let before = buf.px.clone();
    let float = depth == Some(SampleType::F32);
    // Without any of the frame controls the part needs no pixels beyond itself, so it is both the
    // input and the output; a `false` (it could not be developed so) leaves `px` untouched.
    let px = &mut buf.px;
    if !crate::par::nested_rayon(|| camera_raw::develop_region_until(px, part, part, &local, &DevelopInputs::default(), float, &|| false)) {
        return;
    }
    let gray = matches!(mode, ColorMode::Grayscale | ColorMode::Bitmap | ColorMode::Duotone);
    for (p, b) in buf.px.iter_mut().zip(&before) {
        if b[3] <= 0.0 {
            *p = *b;
        } else {
            if gray {
                let g = rgb_to_gray([p[0], p[1], p[2]]);
                p[..3].fill(g);
            }
            p[3] = b[3];
        }
    }
}
