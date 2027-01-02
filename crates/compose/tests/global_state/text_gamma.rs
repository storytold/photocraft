//! Process-wide `psblend::set_text_gamma` changes must invalidate [`PrefixCache`] so cached
//! RGB and CMYK ink prefixes containing partially transparent text never serve stale pixels.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_compose::psblend::{TEXT_GAMMA, set_text_gamma};
use photocraft_compose::{Buffer, PrefixCache, render, render_cached};
use photocraft_doc::{Document, Layer, LayerContent, TextLayer};
use photocraft_geom::Size;
use photocraft_raster::Surface;

struct RestoreTextGamma(f32);

impl Drop for RestoreTextGamma {
    fn drop(&mut self) {
        set_text_gamma(self.0);
    }
}

fn same_bits(got: &Buffer, want: &Buffer, what: &str) {
    assert_eq!(got.rect, want.rect, "{what}: rect");
    let got_bits = got.px.iter().map(|pixel| pixel.map(f32::to_bits));
    let want_bits = want.px.iter().map(|pixel| pixel.map(f32::to_bits));
    assert!(got_bits.eq(want_bits), "{what}: pixels differ");
}

fn rgb_text_doc() -> Document {
    let mut d = Document::with_background("rgb-text-gamma", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::rgb(0.2, 0.2, 0.2));
    let mut text_surface = Surface::new(d.pixel_format());
    text_surface.fill_rect(d.bounds(), &[0.9, 0.2, 0.1, 0.5]);
    let text = Layer::new("text", LayerContent::Text(TextLayer { cache: Some(text_surface), ..Default::default() }));
    let mut top = Layer::raster("top", d.pixel_format());
    top.surface_mut().unwrap().fill_rect(d.bounds(), &[0.1, 0.4, 0.8, 0.25]);
    d.layers.extend([text, top]);
    d
}

fn cmyk_text_doc() -> Document {
    let mut d = Document::with_background("cmyk-text-gamma", Size::new(64, 64), ColorMode::Cmyk, SampleType::U8, Color::WHITE);
    let mut base = Layer::raster("base", d.pixel_format());
    base.surface_mut().unwrap().fill_rect(d.bounds(), &[0.7, 0.6, 0.5, 0.4, 1.0]);
    let mut text_surface = Surface::new(d.pixel_format());
    text_surface.fill_rect(d.bounds(), &[0.1, 0.8, 0.2, 0.0, 0.5]);
    let text = Layer::new("text", LayerContent::Text(TextLayer { cache: Some(text_surface), ..Default::default() }));
    let mut top = Layer::raster("top", d.pixel_format());
    top.surface_mut().unwrap().fill_rect(d.bounds(), &[0.2, 0.3, 0.6, 0.1, 0.25]);
    d.layers.extend([base, text, top]);
    d
}

#[test]
fn prefix_cache_invalidates_when_text_gamma_changes() {
    let _guard = crate::lock_global_state();
    let _restore = RestoreTextGamma(TEXT_GAMMA);
    for (label, doc) in [("rgb", rgb_text_doc()), ("cmyk", cmyk_text_doc())] {
        let bounds = doc.bounds();
        let cache = PrefixCache::default();

        set_text_gamma(1.0);
        let plain_off = render(&doc, bounds);
        let cached_off = render_cached(&doc, bounds, &cache);
        same_bits(&cached_off, &plain_off, &format!("{label}: gamma 1.0"));
        assert!(cache.bytes() > 0, "{label}: prefix should be cached");

        set_text_gamma(2.5);
        let plain_on = render(&doc, bounds);
        assert_ne!(plain_off.px, plain_on.px, "{label}: text_gamma change must affect rendered pixels");

        let hits_before = cache.hits();
        let cached_on = render_cached(&doc, bounds, &cache);
        same_bits(&cached_on, &plain_on, &format!("{label}: gamma 2.5 after cache warm"));
        assert_eq!(cache.hits(), hits_before, "{label}: text_gamma change must invalidate cached prefix tiles");
    }
}
