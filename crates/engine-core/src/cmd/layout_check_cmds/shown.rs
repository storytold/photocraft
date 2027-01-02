//! Which letters of a text show: not those under an opaque layer, masked, or clipped away.

use photocraft_color::blend::BlendMode;
use photocraft_doc::{BlendRange, Document, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::Text;

/// How much of each pixel of `text` its own Blend If range ("This Layer") lets through, times its
/// coverage; `None` without such a range. Read before the letters change colour.
fn passed(doc: &Document, text: &Text, rect: Rect) -> Option<Vec<f32>> {
    let mut layer = text.seen.layer.clone();
    if layer.blend_if.ranges.iter().all(|[this, _]| this.is_full()) {
        return None;
    }
    layer.blend_if.ranges.iter_mut().for_each(|[_, under]| *under = BlendRange::FULL);
    (layer.visible, layer.clipped, layer.opacity, layer.fill_opacity) = (true, false, 1.0, 1.0);
    layer.blend = BlendMode::Normal;
    layer.effects = Default::default();
    layer.mask = None;
    layer.vector_mask = None;
    let mut alone = doc.clone();
    alone.layers = vec![layer].into();
    Some(photocraft_compose::render(&alone, rect).px.iter().map(|p| p[3]).collect())
}

/// `doc` with the letters of `text` over `rect` all black or all white, without its effects
/// and the layers clipped to it.
fn filled(doc: &Document, text: &Text, rect: Rect, value: f32, passed: Option<&[f32]>) -> Option<Document> {
    let own = text.text.cache.as_ref()?;
    let format = own.format();
    let mut samples = own.read_region(rect);
    let colors = format.channels() - usize::from(format.alpha);
    for pixel in samples.chunks_exact_mut(format.channels()) {
        pixel.iter_mut().take(colors).for_each(|v| *v = value);
    }
    for (pixel, alpha) in samples.chunks_exact_mut(format.channels()).zip(passed.filter(|_| format.alpha).iter().copied().flatten()) {
        pixel[colors] = *alpha;
    }
    let mut surface = Surface::new(format);
    surface.write_region(rect, &samples);
    let mut doc = doc.clone();
    let path = doc.path_of(text.seen.layer.id)?;
    let layer = doc.layer_at_mut(&path)?;
    layer.blend = BlendMode::Normal;
    layer.fill_opacity = 1.0;
    layer.effects = Default::default();
    layer.blend_if.ranges.iter_mut().for_each(|[this, _]| *this = BlendRange::FULL);
    if let LayerContent::Text(t) = &mut layer.content {
        t.cache = Some(surface);
    }
    let (mut next, last) = (path.clone(), path.len() - 1);
    next[last] += 1;
    while let Some(layer) = doc.layer_at_mut(&next).filter(|l| l.clipped && !text.seen.layer.clipped) {
        layer.visible = false;
        next[last] += 1;
    }
    Some(doc)
}

/// For each pixel of `rect`, whether a letter of `text` that covers it by `least` or more shows in
/// `doc`, or would without the layer `hidden`: the picture changes with the letter's colour.
pub(super) fn letters(doc: &Document, text: &Text, hidden: Option<LayerId>, rect: Rect, least: f32) -> Vec<bool> {
    let mut doc = doc.clone();
    if let Some(layer) = hidden.and_then(|id| doc.layer_mut(id)) {
        layer.visible = false;
    }
    // The same for both probe colours: the layer alone, whatever its letters' colour.
    let alpha = passed(&doc, text, rect);
    let alpha = alpha.as_deref();
    let (Some(own), Some(black), Some(white)) = (&text.text.cache, filled(&doc, text, rect, 0.0, alpha), filled(&doc, text, rect, 1.0, alpha)) else {
        return vec![false; rect.width() as usize * rect.height() as usize];
    };
    let own = photocraft_compose::surface_to_buffer(own, rect);
    let (black, white) = rayon::join(|| photocraft_compose::render(&black, rect), || photocraft_compose::render(&white, rect));
    let changes = |a: &[f32; 4], b: &[f32; 4]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    let pairs = black.px.iter().zip(&white.px).zip(&own.px);
    pairs.map(|((a, b), own)| own[3] >= least && changes(a, b) > own[3] * text.seen.opacity * 0.1).collect()
}
