//! Mezzotint: every channel becomes nothing or full by its value plus random grain.

use photocraft_geom::Rect;

use crate::fxutil::ncol;
use crate::image::Image;
use crate::noise::hash01;
use crate::{Ctx, MezzotintType};

/// The grain of `kind`: its standard deviation as a share of a channel's range, and how far it is smoothed across and
/// down, in px. The strength fits the measured shares of black and white pixels that flip and the ramp between them
/// (#30870), the smoothing the measured lengths of the white runs in grey 128 (#30869, #30871).
fn grain(kind: MezzotintType) -> (f32, f32, f32) {
    match kind {
        MezzotintType::FineDots => (0.513, 0.0, 0.0),
        MezzotintType::MediumDots => (0.313, 0.51, 0.51),
        MezzotintType::GrainyDots => (0.399, 0.75, 0.75),
        MezzotintType::CoarseDots => (0.382, 0.88, 0.88),
        MezzotintType::ShortLines => (0.276, 1.78, 0.0),
        MezzotintType::MediumLines => (0.206, 2.26, 0.0),
        MezzotintType::LongLines => (0.1, 2.94, 0.0),
        MezzotintType::ShortStrokes => (0.199, 1.32, 0.64),
        MezzotintType::MediumStrokes => (0.276, 2.4, 0.64),
        MezzotintType::LongStrokes => (0.208, 3.88, 0.7),
    }
}

/// The most grain a pixel gets, in standard deviations. The normal noise has rare larger values, which would flip pure
/// black or white in Long Lines; at its strength this stays short of the middle (#30870).
const LIMIT: f32 = 4.9;

/// The weights of a Gaussian of `sigma` px. Their squares add up to 1, so smoothed noise keeps its spread.
fn weights(sigma: f32) -> Vec<f32> {
    let reach = (sigma * 2.5).ceil() as i32;
    let bell: Vec<f32> = (-reach..=reach).map(|d| if d == 0 { 1.0 } else { (-(d * d) as f32 / (2.0 * sigma * sigma)).exp() }).collect();
    let spread = bell.iter().map(|w| w * w).sum::<f32>().sqrt();
    bell.into_iter().map(|w| w / spread).collect()
}

/// Smoothed noise with a standard deviation of 1 for every pixel of `out`, row by row. It is made of document coordinates
/// only, and each value of the same products in the same order, so it does not depend on tiling.
fn field(out: Rect, across: f32, down: f32, seed: u32) -> Vec<f32> {
    let noise = |x: i32, y: i32| {
        let (radius, turn) = (hash01(x, y, 40, seed).max(1e-7), hash01(x, y, 41, seed));
        (-2.0 * radius.ln()).sqrt() * (std::f32::consts::TAU * turn).cos()
    };
    let (across, down) = (weights(across), weights(down));
    let (left, above) = ((across.len() / 2) as i32, (down.len() / 2) as i32);
    let (w, h) = (out.width() as usize, out.height() as usize);
    let mut rows = Vec::with_capacity(w * (h + down.len()));
    // The noise around `out` needs no pixels there, so past the last coordinate it goes on at the first.
    for dy in -above..h as i32 + above {
        let y = out.y0.wrapping_add(dy);
        let line: Vec<f32> = (-left..w as i32 + left).map(|dx| noise(out.x0.wrapping_add(dx), y)).collect();
        rows.extend(line.windows(across.len()).map(|near| near.iter().zip(&across).map(|(v, k)| v * k).sum::<f32>()));
    }
    (0..w * h).map(|i| rows.iter().skip(i).step_by(w).zip(&down).map(|(v, k)| v * k).sum()).collect()
}

/// Every channel of a pixel gets the same amount of grain, so grey stays black and white (#30868). In Lab these are L, a
/// and b themselves (#30873).
pub(crate) fn mezzotint(src: &Image, out: Rect, ctx: &Ctx, kind: MezzotintType, seed: u32) -> Vec<f32> {
    let (strength, across, down) = grain(kind);
    let mut res = src.crop(out);
    for (px, amount) in res.chunks_exact_mut(src.ch).zip(field(out, across, down, seed)) {
        for v in px.iter_mut().take(ncol(ctx, src.ch)) {
            *v = if *v + strength * amount.clamp(-LIMIT, LIMIT) > 0.5 { 1.0 } else { 0.0 };
        }
    }
    res
}
