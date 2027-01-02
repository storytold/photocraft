//! Colour glyphs (COLR v0 and v1 with CPAL, #7711; OpenType SVG, #8336) draw in the font's
//! colours. Synthetic tests splice colour tables (COLR and CPAL, or SVG) into Inter, so no colour
//! font has to be bundled.

use std::sync::Arc;

use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image, encode};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::TextLayer;
use photocraft_doc::text::{AntiAlias, CharStyle, TextRun};
use photocraft_geom::Affine;
use skrifa::raw::TableProvider;
use skrifa::{FontRef, MetadataProvider};

use crate::render::{ink_rect, rasterize};
use crate::{TextEngine, TextLayout, fonts};

/// `font` with extra tables, the table directory rebuilt in tag order.
fn with_tables(font: &[u8], extra: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let be16 = |o: usize| u16::from_be_bytes([font[o], font[o + 1]]) as usize;
    let be32 = |o: usize| u32::from_be_bytes([font[o], font[o + 1], font[o + 2], font[o + 3]]) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..be16(4))
        .map(|i| {
            let r = 12 + 16 * i;
            let (off, len) = (be32(r + 8), be32(r + 12));
            ([font[r], font[r + 1], font[r + 2], font[r + 3]], font[off..off + len].to_vec())
        })
        .collect();
    tables.extend(extra.iter().cloned());
    tables.sort_by_key(|t| t.0);
    let n = tables.len();
    let mut out = font[..4].to_vec();
    let pow = 1usize << (usize::BITS - 1 - n.leading_zeros());
    for v in [n, pow * 16, pow.trailing_zeros() as usize, n * 16 - pow * 16] {
        out.extend_from_slice(&(v as u16).to_be_bytes());
    }
    let offset = 12 + 16 * n;
    let mut data = Vec::new();
    for (tag, body) in &tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&((offset + data.len()) as u32).to_be_bytes());
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        data.extend_from_slice(body);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    out.extend_from_slice(&data);
    out
}

/// A CPAL table with one palette of straight RGBA bytes.
fn cpal(colors: &[[u8; 4]]) -> Vec<u8> {
    let mut t = Vec::new();
    for v in [0u16, colors.len() as u16, 1, colors.len() as u16] {
        t.extend_from_slice(&v.to_be_bytes());
    }
    t.extend_from_slice(&14u32.to_be_bytes());
    t.extend_from_slice(&0u16.to_be_bytes());
    for [r, g, b, a] in colors {
        t.extend_from_slice(&[*b, *g, *r, *a]);
    }
    t
}

/// A COLR v0 table: `base` drawn as `layers` (glyph, palette entry), bottom first.
fn colr_v0(base: u16, layers: &[(u16, u16)]) -> Vec<u8> {
    let mut t = Vec::new();
    t.extend_from_slice(&0u16.to_be_bytes());
    t.extend_from_slice(&1u16.to_be_bytes());
    t.extend_from_slice(&14u32.to_be_bytes());
    t.extend_from_slice(&20u32.to_be_bytes());
    t.extend_from_slice(&(layers.len() as u16).to_be_bytes());
    for v in [base, 0, layers.len() as u16] {
        t.extend_from_slice(&v.to_be_bytes());
    }
    for (g, p) in layers {
        t.extend_from_slice(&g.to_be_bytes());
        t.extend_from_slice(&p.to_be_bytes());
    }
    t
}

/// A COLR v1 table: `base` is its own outline filled with a linear gradient from palette entry 0
/// at x = `x0` to entry 1 at x = `x1` (font units).
fn colr_v1_gradient(base: u16, x0: i16, x1: i16) -> Vec<u8> {
    let mut t = Vec::new();
    // Header: version 1, no v0 records, then the BaseGlyphList right after the 34-byte header.
    t.extend_from_slice(&1u16.to_be_bytes());
    t.extend_from_slice(&0u16.to_be_bytes());
    t.extend_from_slice(&0u32.to_be_bytes());
    t.extend_from_slice(&0u32.to_be_bytes());
    t.extend_from_slice(&0u16.to_be_bytes());
    t.extend_from_slice(&34u32.to_be_bytes());
    for _ in 0..4 {
        t.extend_from_slice(&0u32.to_be_bytes());
    }
    // BaseGlyphList: one record, its paint 10 bytes in.
    t.extend_from_slice(&1u32.to_be_bytes());
    t.extend_from_slice(&base.to_be_bytes());
    t.extend_from_slice(&10u32.to_be_bytes());
    // PaintGlyph (format 10): the child paint 6 bytes in, clipped to `base`.
    t.extend_from_slice(&[10, 0, 0, 6]);
    t.extend_from_slice(&base.to_be_bytes());
    // PaintLinearGradient (format 4): colour line 16 bytes in; p0, p1, p2 (p2 above p0).
    t.extend_from_slice(&[4, 0, 0, 16]);
    for v in [x0, 0, x1, 0, x0, 1000] {
        t.extend_from_slice(&v.to_be_bytes());
    }
    // ColorLine: pad, two stops (offset, palette entry, alpha), F2Dot14.
    t.push(0);
    t.extend_from_slice(&2u16.to_be_bytes());
    for (offset, entry) in [(0i16, 0u16), (1 << 14, 1)] {
        t.extend_from_slice(&offset.to_be_bytes());
        t.extend_from_slice(&entry.to_be_bytes());
        t.extend_from_slice(&(1i16 << 14).to_be_bytes());
    }
    t
}

fn gid(font: &[u8], c: char) -> u16 {
    let f = FontRef::new(font).expect("Inter parses");
    f.charmap().map(c).map_or(0, |g| g.to_u32() as u16)
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// `text` laid out in Inter at 72 dpi, then drawn with `font` (Inter plus colour tables).
fn layout_with(text: &str, font: Vec<u8>, color: Color) -> TextLayout {
    let mut e = TextEngine::new();
    let style = CharStyle { size_pt: 64.0, color, ..Default::default() };
    let layer = TextLayer { text: text.into(), font_family: "Inter".into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() };
    let mut l = e.layout(&layer, 72.0);
    for f in &mut l.faces {
        f.font = parley::FontData::new(parley::fontique::Blob::new(Arc::new(font.clone())), 0);
    }
    l
}

/// Straight RGBA of every covered pixel, as RGB whatever the format.
fn pixels(l: &TextLayout, format: PixelFormat) -> Vec<[f32; 4]> {
    let r = rasterize(l, &Affine::IDENTITY, format, AntiAlias::Sharp);
    let data = r.surface.read_region(r.rect);
    let n = format.channels();
    data.chunks_exact(n)
        .map(|p| {
            let a = p[n - 1];
            let rgb = match format.mode {
                ColorMode::Grayscale => [p[0]; 3],
                _ => [p[0], p[1], p[2]],
            };
            [rgb[0], rgb[1], rgb[2], a]
        })
        .collect()
}

fn depths() -> [PixelFormat; 3] {
    [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F]
}

/// Splice bitmap strikes into Inter's space glyph, which has no visible outline.
fn sbix_space(strikes: &[(u16, u32, [u8; 4])]) -> Vec<u8> {
    let id = gid(fonts::INTER_REGULAR.as_slice(), ' ');
    let strikes: Vec<_> = strikes.iter().map(|&(ppem, side, rgba)| (ppem, vec![SbixRecord::png(id, side, rgba)])).collect();
    sbix_font(&strikes)
}

struct SbixRecord {
    id: u16,
    origin: [i16; 2],
    kind: [u8; 4],
    data: Vec<u8>,
}

impl SbixRecord {
    fn png(id: u16, side: u32, rgba: [u8; 4]) -> Self {
        let pixels = Image::from_u8(side, side, ChannelLayout::Rgba, rgba.repeat((side * side) as usize)).unwrap();
        let data = encode(&pixels, Format::Png, &EncodeOptions::default()).unwrap();
        Self { id, origin: [0; 2], kind: *b"png ", data }
    }

    fn dupe(id: u16, target: u16, origin: [i16; 2]) -> Self {
        Self { id, origin, kind: *b"dupe", data: target.to_be_bytes().to_vec() }
    }
}

fn sbix_font(strikes: &[(u16, Vec<SbixRecord>)]) -> Vec<u8> {
    let inter = fonts::INTER_REGULAR.as_slice();
    let count = FontRef::new(inter).unwrap().maxp().unwrap().num_glyphs();
    let mut sbix = vec![0, 1, 0, 1];
    sbix.extend_from_slice(&(strikes.len() as u32).to_be_bytes());
    sbix.resize(8 + 4 * strikes.len(), 0);
    let start = 4 + 4 * (u32::from(count) + 1);
    for (i, (ppem, records)) in strikes.iter().enumerate() {
        let strike = sbix.len() as u32;
        sbix[8 + 4 * i..12 + 4 * i].copy_from_slice(&strike.to_be_bytes());
        sbix.extend_from_slice(&ppem.to_be_bytes());
        sbix.extend_from_slice(&72u16.to_be_bytes());
        let mut data = Vec::new();
        for id in 0..=count {
            sbix.extend_from_slice(&(start + data.len() as u32).to_be_bytes());
            if let Some(record) = records.iter().find(|record| record.id == id) {
                for origin in record.origin {
                    data.extend_from_slice(&origin.to_be_bytes());
                }
                data.extend_from_slice(&record.kind);
                data.extend_from_slice(&record.data);
            }
        }
        sbix.extend_from_slice(&data);
    }
    with_tables(inter, &[(*b"sbix", sbix)])
}

#[test]
fn sbix_bitmap_uses_its_own_colour_and_text_opacity() {
    let mut color = Color::BLACK;
    color.alpha = 0.5;
    let layout = layout_with(" ", sbix_space(&[(64, 8, RED)]), color);
    for format in depths() {
        let pixels = pixels(&layout, format);
        assert!(pixels.iter().any(|p| p[0] > 0.99 && p[1] < 0.01 && p[2] < 0.01 && (p[3] - 0.5).abs() < 0.01));
    }
}

#[test]
fn png_strike_charges_input_bytes_for_each_decode() {
    use crate::{bitmap_glyphs, color_glyphs::Limits, raster::Xform};
    use skrifa::{GlyphId, bitmap::BitmapData};

    let bytes = sbix_space(&[(64, 1, RED)]);
    let font = FontRef::new(&bytes).unwrap();
    let glyph = bitmap_glyphs::get(&font, GlyphId::new(u32::from(gid(&bytes, ' '))), 64.0).unwrap();
    let BitmapData::Png(png) = glyph.data else { panic!("fixture must be PNG") };
    let mut limits = Limits { bytes: u64::MAX, work: png.len() as u64 + 2 };
    let mut pixels = [0.0; 4];
    let mut paint = || bitmap_glyphs::paint(&glyph, &Xform::IDENTITY, 1.0, &PixelFormat::RGBA8, &mut pixels, (1, 1), &mut limits);
    assert_eq!(paint(), Some(true), "the first decode fits the budget");
    assert_eq!(paint(), None, "the second decode exceeds the cumulative budget");
    assert_eq!(pixels, [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn scaled_bitmap_glyph_uses_the_larger_strike_for_paint_and_bounds() {
    // Different colours identify each strike. The larger strike also has different ink
    // bounds, so this checks that measuring and painting agree on the source.
    let font = sbix_space(&[(64, 8, RED), (128, 24, BLUE)]);
    let layout = layout_with(" ", font, Color::BLACK);
    for (scale, side, channel) in [(1.0, 8, 0), (2.0, 24, 2)] {
        let transform = Affine::scale(scale);
        let r = rasterize(&layout, &transform, PixelFormat::RGBA8, AntiAlias::Smooth);
        assert_eq!(r.surface.content_bounds().width(), side, "painted ink width at {scale}×");
        // The raster pads the ink by a pixel at each edge, but a larger strike would widen it further.
        let raster = r.rect.width();
        assert!((side..=side + 2).contains(&raster), "raster width at {scale}×: {raster}");
        assert!(r.surface.read_region(r.rect).as_chunks::<4>().0.iter().any(|p| p[3] > 0.99 && p[channel] > 0.99), "strike colour at {scale}×");
    }
}

#[test]
fn sbix_dupe_uses_the_referenced_png_with_its_own_origin() {
    use crate::bitmap_glyphs;
    use skrifa::GlyphId;

    let inter = fonts::INTER_REGULAR.as_slice();
    let (space, a, b) = (gid(inter, ' '), gid(inter, 'A'), gid(inter, 'B'));
    let font = sbix_font(&[(64, vec![SbixRecord::dupe(space, a, [3, 4]), SbixRecord::dupe(a, b, [15, 16]), SbixRecord::png(b, 8, RED)])]);
    let g = bitmap_glyphs::get(&FontRef::new(&font).unwrap(), GlyphId::new(u32::from(space)), 64.0).unwrap();
    assert_eq!([g.inner_bearing_x, g.inner_bearing_y], [3.0, 4.0]);
    assert!(pixels(&layout_with(" ", font, Color::BLACK), PixelFormat::RGBA8).contains(&[1.0, 0.0, 0.0, 1.0]));
    let cycle = sbix_font(&[(64, vec![SbixRecord::dupe(space, a, [0, 0]), SbixRecord::dupe(a, space, [0, 0])])]);
    assert!(bitmap_glyphs::get(&FontRef::new(&cycle).unwrap(), GlyphId::new(u32::from(space)), 64.0).is_none());
}

#[test]
fn unusable_nominal_bitmap_does_not_hide_the_output_strike() {
    let space = gid(fonts::INTER_REGULAR.as_slice(), ' ');
    let mut oversized = SbixRecord::png(space, 8, RED);
    // The dimensions alone suffice to reject this record before decoding it.
    oversized.data[16..20].copy_from_slice(&1025u32.to_be_bytes());
    let font = sbix_font(&[(64, vec![oversized]), (128, vec![SbixRecord::png(space, 24, BLUE)])]);
    let r = rasterize(&layout_with(" ", font, Color::BLACK), &Affine::scale(2.0), PixelFormat::RGBA8, AntiAlias::Smooth);
    assert_eq!(r.surface.content_bounds().width(), 24);
    assert!(r.surface.read_region(r.rect).as_chunks::<4>().0.contains(&[0.0, 0.0, 1.0, 1.0]));
}

#[test]
fn shrinking_a_bitmap_preserves_a_thin_border() {
    use crate::{bitmap_glyphs, color_glyphs::Limits, raster::Xform};
    use skrifa::bitmap::{BitmapData, BitmapGlyph, Origin};

    let mut pixels = vec![0; 64 * 64 * 4];
    for y in 0..64 {
        for x in 0..64 {
            if x == 0 || x == 63 || y == 0 || y == 63 {
                let i = (y * 64 + x) * 4;
                pixels[i..i + 4].copy_from_slice(&[0, 0, 255, 255]);
            }
        }
    }
    let glyph = BitmapGlyph {
        data: BitmapData::Bgra(&pixels),
        width: 64,
        height: 64,
        bearing_x: 0.0,
        bearing_y: 0.0,
        inner_bearing_x: 0.0,
        inner_bearing_y: 0.0,
        ppem_x: 64.0,
        ppem_y: 64.0,
        advance: None,
        placement_origin: Origin::TopLeft,
    };
    let mut out = [0.0; 8 * 8 * 4];
    let m = Xform([0.125, 0.0, 0.0, 0.125, 0.0, 0.0]);
    let mut limits = Limits { bytes: 128 * 1024, work: 20_000 };
    assert_eq!(bitmap_glyphs::paint(&glyph, &m, 1.0, &PixelFormat::RGBA8, &mut out, (8, 8), &mut limits), Some(true));
    let out = out.as_chunks::<4>().0;
    assert_eq!(out[3], [0.125, 0.0, 0.0, 0.125]);
    assert_eq!(out[3 * 8 + 3], [0.0; 4]);
}

#[test]
fn undecodable_bitmap_keeps_the_outline_and_its_bounds() {
    let inter = fonts::INTER_REGULAR.as_slice();
    let mut record = SbixRecord::png(gid(inter, 'H'), 8, RED);
    record.data.truncate(33); // Preserve the PNG header, but remove its image data.
    let color = Color::rgb(0.0, 1.0, 0.0);
    let layout = layout_with("H", sbix_font(&[(64, vec![record])]), color);
    let reference = layout_with("H", inter.to_vec(), color);
    let render = |layout| rasterize(layout, &Affine::IDENTITY, PixelFormat::RGBA8, AntiAlias::Smooth);
    let expected = render(&reference);
    let actual = render(&layout);
    assert!(!expected.surface.content_bounds().is_empty());
    assert_eq!(actual.surface.content_bounds(), expected.surface.content_bounds());
    assert_eq!(actual.surface.read_region(expected.rect), expected.surface.read_region(expected.rect));
}

#[test]
fn bitmap_budget_exhaustion_keeps_painted_emoji_and_plain_text() {
    use crate::render::rasterize_passes;

    let inter = fonts::INTER_REGULAR.as_slice();
    let record = SbixRecord::png(gid(inter, ' '), 64, RED);
    let color = Color::rgb(0.0, 1.0, 0.0);
    let plain = layout_with("  H", inter.to_vec(), color);
    let bounds = ink_rect(&plain, &Affine::IDENTITY);
    let work = u64::from(bounds.width()) * u64::from(bounds.height()) + 2 * 64 * 64 + record.data.len() as u64 + 256;
    let mixed = layout_with("  H", sbix_font(&[(64, vec![record])]), color);
    let r = rasterize_passes(&mixed, &Affine::IDENTITY, PixelFormat::RGBA8, AntiAlias::Smooth, None, true, work).unwrap();
    let pixels = r.surface.read_region(r.rect);
    let pixels = pixels.as_chunks::<4>().0;
    assert!(pixels.contains(&[1.0, 0.0, 0.0, 1.0]), "the bitmap that fit the budget is preserved");
    assert!(pixels.contains(&[0.0, 1.0, 0.0, 1.0]), "ordinary text is preserved");
    let full = rasterize(&mixed, &Affine::IDENTITY, PixelFormat::RGBA8, AntiAlias::Smooth);
    assert_ne!(r.surface.content_bounds(), full.surface.content_bounds(), "the second bitmap did not fit");
}

#[cfg(target_os = "macos")]
#[test]
fn macos_emoji_renders_in_colour_with_the_default_font() {
    let mut engine = TextEngine::with_system_fonts();
    assert!(engine.has_family("Apple Color Emoji"));
    let layer = TextLayer { text: "Hello 🐺 World".into(), size_pt: 48.0, ..Default::default() };
    for format in depths() {
        let (layout, rendered) = engine.render(&layer, 72.0, format);
        let shaped_wolf = layout.glyphs.iter().any(|g| {
            let face = &layout.faces[g.face as usize];
            FontRef::from_index(face.font.data.as_ref(), face.font.index)
                .is_ok_and(|font| g.id != 0 && font.charmap().map('🐺').is_some_and(|id| id.to_u32() == g.id))
        });
        assert!(shaped_wolf, "the system fallback must shape the wolf emoji");
        assert!(rendered.rect.width() > 10 && rendered.rect.height() > 10, "{:?}", rendered.rect);
        let pixels = rendered.surface.read_region(rendered.rect);
        assert!(
            pixels.as_chunks::<4>().0.iter().any(|&[r, g, b, a]| a > 0.8 && r.max(g).max(b) - r.min(g).min(b) > 0.04),
            "the wolf emoji must have coloured ink"
        );
    }
}

#[test]
fn colr_v0_layers_take_their_palette_colours_not_the_text_colour() {
    let inter = fonts::INTER_REGULAR.as_slice();
    let (h, i) = (gid(inter, 'H'), gid(inter, 'I'));
    // H is red; an I on top takes the text colour (palette entry 0xFFFF).
    let font = with_tables(inter, &[(*b"COLR", colr_v0(h, &[(h, 0), (i, 0xFFFF)])), (*b"CPAL", cpal(&[RED]))]);
    let green = Color::rgb(0.0, 1.0, 0.0);
    for format in depths() {
        let px = pixels(&layout_with("H", font.clone(), green), format);
        let solid: Vec<_> = px.iter().filter(|p| p[3] > 0.99).collect();
        assert!(!solid.is_empty(), "{format:?}: nothing drawn");
        let red = solid.iter().filter(|p| p[0] > 0.98 && p[1] < 0.02 && p[2] < 0.02).count();
        let fg = solid.iter().filter(|p| p[1] > 0.98 && p[0] < 0.02 && p[2] < 0.02).count();
        assert!(red > 50, "{format:?}: {red} red pixels");
        assert!(fg > 20, "{format:?}: {fg} pixels in the text colour");
        // The rest are the I's anti-aliased edge over the red: mixes of the two, nothing else.
        assert!(solid.len() - red - fg < 20, "{format:?}: {} mixed pixels", solid.len() - red - fg);
        assert!(solid.iter().all(|p| p[2] < 0.02 && (p[0] + p[1] - 1.0).abs() < 0.03), "{format:?}: a colour that is neither");
    }
    // Without the colour tables the same glyph is all text colour.
    let px = pixels(&layout_with("H", inter.to_vec(), green), PixelFormat::RGBA8);
    assert!(px.iter().filter(|p| p[3] > 0.99).all(|p| p[1] > 0.98 && p[0] < 0.02));
}

#[test]
fn colour_glyph_takes_the_text_colours_opacity_and_any_colour_mode() {
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let font = with_tables(inter, &[(*b"COLR", colr_v0(h, &[(h, 0)])), (*b"CPAL", cpal(&[RED]))]);
    let px = pixels(&layout_with("H", font.clone(), Color::rgba(0.0, 0.0, 0.0, 0.5)), PixelFormat::RGBA8);
    let top = px.iter().map(|p| p[3]).fold(0.0, f32::max);
    assert!((top - 0.5).abs() < 0.01, "max alpha {top}");
    assert!(px.iter().filter(|p| p[3] > 0.1).all(|p| p[0] > 0.98 && p[1] < 0.02), "red at half opacity");
    // Grayscale documents get the red's grey.
    let gray = PixelFormat::new(ColorMode::Grayscale, SampleType::U16, true);
    let px = pixels(&layout_with("H", font, Color::BLACK), gray);
    let solid: Vec<_> = px.iter().filter(|p| p[3] > 0.99).collect();
    assert!(!solid.is_empty() && solid.iter().all(|p| p[0] > 0.1 && p[0] < 0.6), "{:?}", solid.first());
}

#[test]
fn colour_glyph_ink_covers_its_layers() {
    let inter = fonts::INTER_REGULAR.as_slice();
    let (i, w) = (gid(inter, 'I'), gid(inter, 'W'));
    // A narrow I drawn as a wide W: the layer's ink is the glyph's ink.
    let font = with_tables(inter, &[(*b"COLR", colr_v0(i, &[(w, 0)])), (*b"CPAL", cpal(&[RED]))]);
    let plain = ink_rect(&layout_with("I", inter.to_vec(), Color::BLACK), &Affine::IDENTITY);
    let colour = ink_rect(&layout_with("I", font.clone(), Color::BLACK), &Affine::IDENTITY);
    assert!(colour.width() > plain.width() * 3, "{plain:?} vs {colour:?}");
    let px = pixels(&layout_with("I", font, Color::BLACK), PixelFormat::RGBA8);
    assert!(px.iter().filter(|p| p[3] > 0.99).count() > 400);
}

#[test]
fn colr_v1_gradient_runs_across_the_glyph() {
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let upem =
        FontRef::new(inter).map(|f| f.metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()).units_per_em).unwrap_or(2048);
    let font = with_tables(inter, &[(*b"COLR", colr_v1_gradient(h, 0, upem as i16 * 3 / 4)), (*b"CPAL", cpal(&[RED, BLUE]))]);
    for format in depths() {
        let l = layout_with("H", font.clone(), Color::BLACK);
        let r = rasterize(&l, &Affine::IDENTITY, format, AntiAlias::Sharp);
        let w = r.rect.width() as usize;
        let data = r.surface.read_region(r.rect);
        let px: Vec<[f32; 4]> = data.as_chunks::<4>().0.to_vec();
        // The leftmost opaque column is mostly red, the rightmost mostly blue, with no green.
        let opaque: Vec<(usize, [f32; 4])> = px.iter().enumerate().filter(|(_, p)| p[3] > 0.99).map(|(i, p)| (i % w, *p)).collect();
        let (lo, hi) = (opaque.iter().map(|o| o.0).min().unwrap_or(0), opaque.iter().map(|o| o.0).max().unwrap_or(0));
        assert!(hi > lo + 10, "{format:?}: drawn {lo}..{hi}");
        for (x, p) in &opaque {
            assert!(p[1] < 0.02, "{format:?}: green at {x}");
            if *x == lo {
                assert!(p[0] > 0.8 && p[2] < 0.2, "{format:?}: left {p:?}");
            }
            if *x == hi {
                assert!(p[2] > 0.8 && p[0] < 0.2, "{format:?}: right {p:?}");
            }
        }
    }
}

#[test]
fn checked_redraw_reports_layered_colour_glyph_work_exhaustion() {
    use crate::render::{MAX_PASS_PIXELS, check_raster_limits, rasterize_passes};

    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let font = with_tables(inter, &[(*b"COLR", colr_v1_gradient(h, 0, 1500)), (*b"CPAL", cpal(&[RED, BLUE]))]);
    let xf = Affine::IDENTITY;
    let format = PixelFormat::RGBA8;
    let plain = layout_with("I", font.clone(), Color::BLACK);
    let plain_ink = ink_rect(&plain, &xf);
    let limit = u64::from(plain_ink.width()) * u64::from(plain_ink.height()) + 1;
    assert!(rasterize_passes(&plain, &xf, format, AntiAlias::Sharp, None, true, limit).is_ok());

    let mixed = layout_with("IH", font, Color::BLACK);
    assert!(check_raster_limits(&mixed, &xf, format, None).is_ok());
    assert_eq!(rasterize_passes(&mixed, &xf, format, AntiAlias::Sharp, None, true, limit).err(), Some(ink_rect(&mixed, &xf)));
    assert!(rasterize_passes(&mixed, &xf, format, AntiAlias::Sharp, None, true, MAX_PASS_PIXELS).is_ok());

    let empty = TextLayout::default();
    let blank = rasterize_passes(&empty, &xf, format, AntiAlias::Sharp, None, true, 0).unwrap();
    assert!(blank.rect.is_empty());
}

/// A COLR v1 table whose `base` paints itself (PaintColrGlyph), a cycle skrifa refuses to walk.
fn colr_v1_cycle(base: u16) -> Vec<u8> {
    let mut t = Vec::new();
    for v in [1u16, 0] {
        t.extend_from_slice(&v.to_be_bytes());
    }
    t.extend_from_slice(&0u32.to_be_bytes());
    t.extend_from_slice(&0u32.to_be_bytes());
    t.extend_from_slice(&0u16.to_be_bytes());
    t.extend_from_slice(&34u32.to_be_bytes());
    for _ in 0..4 {
        t.extend_from_slice(&0u32.to_be_bytes());
    }
    t.extend_from_slice(&1u32.to_be_bytes());
    t.extend_from_slice(&base.to_be_bytes());
    t.extend_from_slice(&10u32.to_be_bytes());
    // PaintColrGlyph (format 11) of itself.
    t.push(11);
    t.extend_from_slice(&base.to_be_bytes());
    t
}

#[test]
fn a_colour_glyph_skrifa_cannot_walk_draws_its_outline() {
    // A paint graph that loops back on itself fails in skrifa; the glyph keeps its plain
    // outline in the text colour instead of vanishing.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let font = with_tables(inter, &[(*b"COLR", colr_v1_cycle(h)), (*b"CPAL", cpal(&[RED]))]);
    let green = Color::rgb(0.0, 1.0, 0.0);
    let px = pixels(&layout_with("H", font, green), PixelFormat::RGBA8);
    let solid: Vec<_> = px.iter().filter(|p| p[3] > 0.99).collect();
    assert!(solid.len() > 100, "{} pixels", solid.len());
    assert!(solid.iter().all(|p| p[1] > 0.98 && p[0] < 0.02), "{:?}", solid.first());
}

#[test]
fn a_colour_glyph_without_a_base_outline_still_paints() {
    // The base glyph has no outline of its own (no glyf entry); its colour layer does.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let base = 60000u16;
    let font = with_tables(inter, &[(*b"COLR", colr_v0(base, &[(h, 0)])), (*b"CPAL", cpal(&[RED]))]);
    assert!(FontRef::new(&font).is_ok_and(|f| f.outline_glyphs().get(skrifa::GlyphId::new(base.into())).is_none()));
    let mut l = layout_with("H", font, Color::BLACK);
    for g in &mut l.glyphs {
        g.id = base.into();
    }
    let px = pixels(&l, PixelFormat::RGBA8);
    let red = px.iter().filter(|p| p[3] > 0.99 && p[0] > 0.98 && p[1] < 0.02).count();
    assert!(red > 100, "{red} red pixels");
}

#[test]
fn colour_glyphs_keep_extended_text_colours_in_float_documents() {
    // A layer in the text colour (palette entry 0xFFFF) keeps HDR and signed components in a
    // float document, as plain glyphs do, and stays bounded in integer ones.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let font = with_tables(inter, &[(*b"COLR", colr_v0(h, &[(h, 0xFFFF)])), (*b"CPAL", cpal(&[RED]))]);
    let color = Color::rgba(2.5, -0.25, 0.5, 1.0);
    let float = pixels(&layout_with("H", font.clone(), color), PixelFormat::RGBA32F);
    let covered: Vec<_> = float.iter().filter(|p| p[3] > 0.01).collect();
    assert!(covered.len() > 100);
    assert!(covered.iter().all(|p| (p[0] - 2.5).abs() < 1e-4 && (p[1] + 0.25).abs() < 1e-4), "{:?}", covered.first());
    let int = pixels(&layout_with("H", font, color), PixelFormat::RGBA8);
    assert!(int.iter().filter(|p| p[3] > 0.01).all(|p| p[0] == 1.0 && p[1] == 0.0));
}

/// A COLR v1 table whose `base` paints `paint` (format bytes, offsets relative to each table).
fn colr_v1(base: u16, paint: &[u8]) -> Vec<u8> {
    let mut t = Vec::new();
    for v in [1u16, 0] {
        t.extend_from_slice(&v.to_be_bytes());
    }
    t.extend_from_slice(&0u32.to_be_bytes());
    t.extend_from_slice(&0u32.to_be_bytes());
    t.extend_from_slice(&0u16.to_be_bytes());
    t.extend_from_slice(&34u32.to_be_bytes());
    for _ in 0..4 {
        t.extend_from_slice(&0u32.to_be_bytes());
    }
    t.extend_from_slice(&1u32.to_be_bytes());
    t.extend_from_slice(&base.to_be_bytes());
    t.extend_from_slice(&10u32.to_be_bytes());
    t.extend_from_slice(paint);
    t
}

/// `depth` PaintComposites, each with the next one as both its source and its backdrop, over
/// `base` filled with palette entry `entry`: 2^depth fills from a few dozen bytes.
fn fan_out(base: u16, depth: usize, entry: u16) -> Vec<u8> {
    let mut p = Vec::new();
    for _ in 0..depth {
        // PaintComposite (format 32): source 8 bytes in, SrcOver, backdrop 8 bytes in.
        p.extend_from_slice(&[32, 0, 0, 8, 3, 0, 0, 8]);
    }
    // PaintGlyph (format 10) of `base`, then PaintSolid (format 2), alpha 1.
    p.extend_from_slice(&[10, 0, 0, 6]);
    p.extend_from_slice(&base.to_be_bytes());
    p.push(2);
    p.extend_from_slice(&entry.to_be_bytes());
    p.extend_from_slice(&(1i16 << 14).to_be_bytes());
    p
}

#[test]
fn a_colour_glyph_that_fans_out_draws_its_outline() {
    // A small graph that reuses both children of every composite would be walked 65536 times
    // over (for the bounds, the ink and the paint); skrifa stops after a fixed number of paints
    // and the glyph keeps its plain outline, as with a cycle.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let font = with_tables(inter, &[(*b"COLR", colr_v1(h, &fan_out(h, 16, 0))), (*b"CPAL", cpal(&[RED]))]);
    let green = Color::rgb(0.0, 1.0, 0.0);
    let px = pixels(&layout_with("H", font, green), PixelFormat::RGBA8);
    let solid: Vec<_> = px.iter().filter(|p| p[3] > 0.99).collect();
    assert!(solid.len() > 100, "{} pixels", solid.len());
    assert!(solid.iter().all(|p| p[1] > 0.98 && p[0] < 0.02), "{:?}", solid.first());
}

#[test]
fn a_hidden_colour_glyph_does_not_spend_the_visible_texts_budget() {
    // A huge colour H at opacity 0 whose paint alone would overrun the pixel budget, then a
    // plain I in green: the H paints nothing anyway, and the I still shows.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let font = with_tables(inter, &[(*b"COLR", colr_v1(h, &fan_out(h, 11, 0))), (*b"CPAL", cpal(&[RED]))]);
    let style = |color| CharStyle { size_pt: 600.0, color, ..Default::default() };
    let runs = vec![TextRun { len: 1, style: style(Color::TRANSPARENT) }, TextRun { len: 1, style: style(Color::rgb(0.0, 1.0, 0.0)) }];
    let layer = TextLayer { text: "HI".into(), font_family: "Inter".into(), runs, ..Default::default() };
    let mut l = TextEngine::new().layout(&layer, 72.0);
    for f in &mut l.faces {
        f.font = parley::FontData::new(parley::fontique::Blob::new(Arc::new(font.clone())), 0);
    }
    let px = pixels(&l, PixelFormat::RGBA8);
    let green = px.iter().filter(|p| p[3] > 0.99 && p[1] > 0.98 && p[0] < 0.02).count();
    assert!(green > 1000, "{green} green pixels");
    assert!(px.iter().all(|p| p[3] < 0.01 || p[0] < 0.02), "the hidden H showed");
}

#[test]
fn colour_glyph_layers_in_the_text_colour_keep_its_cmyk_components() {
    // In a CMYK document a K-only text colour stays K only in a 0xFFFF layer, as in plain text,
    // instead of coming back from sRGB as a four-colour black.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let font = with_tables(inter, &[(*b"COLR", colr_v0(h, &[(h, 0xFFFF)])), (*b"CPAL", cpal(&[RED]))]);
    let k = Color { mode: ColorMode::Cmyk, c: [0.0, 0.0, 0.0, 1.0], alpha: 1.0 };
    let r = rasterize(&layout_with("H", font, k), &Affine::IDENTITY, PixelFormat::CMYKA8, AntiAlias::Sharp);
    let data = r.surface.read_region(r.rect);
    let solid: Vec<&[f32; 5]> = data.as_chunks::<5>().0.iter().filter(|p| p[4] > 0.99).collect();
    assert!(solid.len() > 100, "{} pixels", solid.len());
    assert!(solid.iter().all(|p| p[0] < 0.01 && p[1] < 0.01 && p[2] < 0.01 && p[3] > 0.99), "{:?}", solid.first());
}

/// An `SVG ` table with one document for the glyphs `first..=last`.
fn svg_table(first: u16, last: u16, doc: &[u8]) -> Vec<u8> {
    let mut t = Vec::new();
    // Version, the document list's offset, reserved.
    t.extend_from_slice(&0u16.to_be_bytes());
    t.extend_from_slice(&10u32.to_be_bytes());
    t.extend_from_slice(&0u32.to_be_bytes());
    // The document list: one record, its document right after it (offsets from the list).
    t.extend_from_slice(&1u16.to_be_bytes());
    t.extend_from_slice(&first.to_be_bytes());
    t.extend_from_slice(&last.to_be_bytes());
    t.extend_from_slice(&14u32.to_be_bytes());
    t.extend_from_slice(&(doc.len() as u32).to_be_bytes());
    t.extend_from_slice(doc);
    t
}

/// A glyph document holding `glyph`'s element, drawn as `body` (glyph units, y down).
fn svg_doc(glyph: u16, body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg"><g id="glyph{glyph}">{body}</g></svg>"#)
}

fn upem(font: &[u8]) -> f32 {
    FontRef::new(font).map_or(2048.0, |f| f.metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()).units_per_em.into())
}

#[test]
fn svg_glyph_draws_its_gradient_not_the_text_colour() {
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let body = format!(
        r#"<defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" x2="{w}"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><rect x="0" y="{y}" width="{w}" height="{hgt}" fill="url(#g)"/>"#,
        w = u * 0.75,
        y = -u * 0.7,
        hgt = u * 0.7
    );
    let doc = svg_doc(h, &body);
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, doc.as_bytes()))]);
    let green = Color::rgb(0.0, 1.0, 0.0);
    for format in depths() {
        let l = layout_with("H", font.clone(), green);
        let r = rasterize(&l, &Affine::IDENTITY, format, AntiAlias::Sharp);
        let w = r.rect.width() as usize;
        let data = r.surface.read_region(r.rect);
        let px: Vec<[f32; 4]> = data.as_chunks::<4>().0.to_vec();
        // The leftmost opaque column is mostly red, the rightmost mostly blue, none is green.
        let opaque: Vec<(usize, [f32; 4])> = px.iter().enumerate().filter(|(_, p)| p[3] > 0.99).map(|(i, p)| (i % w, *p)).collect();
        let (lo, hi) = (opaque.iter().map(|o| o.0).min().unwrap_or(0), opaque.iter().map(|o| o.0).max().unwrap_or(0));
        assert!(hi > lo + 10, "{format:?}: drawn {lo}..{hi}");
        for (x, p) in &opaque {
            assert!(p[1] < 0.02, "{format:?}: green at {x}");
            if *x == lo {
                assert!(p[0] > 0.8 && p[2] < 0.2, "{format:?}: left {p:?}");
            }
            if *x == hi {
                assert!(p[2] > 0.8 && p[0] < 0.2, "{format:?}: right {p:?}");
            }
        }
    }
    // A gzip-compressed document draws the same.
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gz, doc.as_bytes()).expect("gzip in memory");
    let packed = with_tables(inter, &[(*b"SVG ", svg_table(h, h, &gz.finish().expect("gzip in memory")))]);
    assert_eq!(pixels(&layout_with("H", packed, green), PixelFormat::RGBA8), pixels(&layout_with("H", font, green), PixelFormat::RGBA8));
}

#[test]
fn svg_glyph_stands_upright_on_the_baseline_and_sets_the_ink() {
    // A narrow I drawn as a wide bar in the upper half of the em, above the baseline (SVG glyph
    // y points down), moved there by the glyph element's own transform: the ink is the bar's,
    // wider than the I and ending above its foot.
    let inter = fonts::INTER_REGULAR.as_slice();
    let i = gid(inter, 'I');
    let u = upem(inter);
    let doc = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><g id="glyph{i}" transform="translate(0 {})"><rect width="{}" height="{}" fill="red"/></g></svg>"#,
        -u * 0.7,
        u * 1.5,
        u * 0.35
    );
    let font = with_tables(inter, &[(*b"SVG ", svg_table(i, i, doc.as_bytes()))]);
    let plain = ink_rect(&layout_with("I", inter.to_vec(), Color::BLACK), &Affine::IDENTITY);
    let colour = ink_rect(&layout_with("I", font.clone(), Color::BLACK), &Affine::IDENTITY);
    assert!(colour.width() > plain.width() * 3, "{plain:?} vs {colour:?}");
    assert!(colour.y1 < plain.y1 - 10 && colour.y0 > plain.y0 - 4, "{plain:?} vs {colour:?}");
    let px = pixels(&layout_with("I", font, Color::BLACK), PixelFormat::RGBA8);
    let red = px.iter().filter(|p| p[3] > 0.99 && p[0] > 0.98 && p[1] < 0.02).count();
    assert!(red > 400, "{red} red pixels");
}

#[test]
fn svg_glyph_context_fill_takes_the_text_colour_and_its_opacity() {
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let body = format!(r#"<rect x="0" y="{}" width="{}" height="{}" fill="context-fill"/>"#, -u * 0.7, u * 0.7, u * 0.7);
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, svg_doc(h, &body).as_bytes()))]);
    let px = pixels(&layout_with("H", font.clone(), Color::rgb(0.0, 1.0, 0.0)), PixelFormat::RGBA8);
    let solid: Vec<_> = px.iter().filter(|p| p[3] > 0.99).collect();
    assert!(solid.len() > 1000, "{} pixels", solid.len());
    assert!(solid.iter().all(|p| p[1] > 0.98 && p[0] < 0.02 && p[2] < 0.02), "{:?}", solid.first());
    let px = pixels(&layout_with("H", font, Color::rgba(0.0, 1.0, 0.0, 0.5)), PixelFormat::RGBA8);
    let top = px.iter().map(|p| p[3]).fold(0.0, f32::max);
    assert!((top - 0.5).abs() < 0.01, "max alpha {top}");
}

#[test]
fn an_svg_glyph_that_cannot_be_drawn_keeps_its_outline() {
    // A document without the glyph's element, and one that is not XML: the H keeps its outline in
    // the text colour instead of disappearing.
    let inter = fonts::INTER_REGULAR.as_slice();
    let (h, i) = (gid(inter, 'H'), gid(inter, 'I'));
    let green = Color::rgb(0.0, 1.0, 0.0);
    let plain = pixels(&layout_with("H", inter.to_vec(), green), PixelFormat::RGBA8);
    let elsewhere = svg_doc(i, r#"<rect width="500" height="500" fill="red"/>"#);
    for doc in [elsewhere.as_bytes(), b"<svg".as_slice()] {
        let font = with_tables(inter, &[(*b"SVG ", svg_table(h, i.max(h), doc))]);
        assert_eq!(pixels(&layout_with("H", font, green), PixelFormat::RGBA8), plain);
    }
}

#[test]
fn an_svg_glyph_can_be_its_whole_document() {
    // The glyph's id on the root `<svg>` (no inner element of that id): the document is the glyph
    // and draws in its own red, not as the outline in the text colour.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let doc =
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" id="glyph{h}"><rect y="{}" width="{}" height="{}" fill="red"/></svg>"#, -u * 0.7, u * 0.7, u * 0.7);
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, doc.as_bytes()))]);
    let px = pixels(&layout_with("H", font, Color::rgb(0.0, 1.0, 0.0)), PixelFormat::RGBA8);
    let red = px.iter().filter(|p| p[3] > 0.99 && p[0] > 0.98 && p[1] < 0.02).count();
    assert!(red > 1000, "{red} red pixels");
    assert!(px.iter().all(|p| p[3] < 0.01 || p[1] < 0.02), "the outline showed");
}

#[test]
fn text_anti_aliasing_keeps_an_svg_glyphs_own_opacity() {
    // A rectangle at 40 % fill opacity: every anti-aliasing mode keeps its inside at 40 %, and
    // without anti-aliasing it has hard edges (no pixel between clear and its opacity).
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let body = format!(r#"<rect x="{}" y="{}" width="{}" height="{}" fill="red" fill-opacity="0.4"/>"#, u * 0.013, -u * 0.71, u * 0.7, u * 0.7);
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, svg_doc(h, &body).as_bytes()))]);
    for aa in [AntiAlias::None, AntiAlias::Sharp, AntiAlias::Strong, AntiAlias::Smooth] {
        let r = rasterize(&layout_with("H", font.clone(), Color::BLACK), &Affine::IDENTITY, PixelFormat::RGBA8, aa);
        let data = r.surface.read_region(r.rect);
        let alpha: Vec<f32> = data.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        let inside = alpha.iter().filter(|a| (**a - 0.4).abs() < 0.02).count();
        assert!(inside > 1000, "{aa:?}: {inside} pixels at the rectangle's opacity");
        assert!(alpha.iter().all(|a| *a < 0.42), "{aa:?}: more opaque than the rectangle");
        if aa == AntiAlias::None {
            assert!(alpha.iter().all(|a| *a < 0.01 || (*a - 0.4).abs() < 0.02), "soft edge without anti-aliasing");
        }
    }
}

#[test]
fn svg_context_fill_in_the_text_colour_keeps_its_cmyk_components() {
    // A K-only grey whose sRGB is between two 8-bit steps: the context-fill rectangle stays K only
    // in a CMYK document, as plain and COLR glyphs do.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let body = format!(r#"<rect x="0" y="{}" width="{}" height="{}" fill="context-fill"/>"#, -u * 0.7, u * 0.7, u * 0.7);
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, svg_doc(h, &body).as_bytes()))]);
    let k = Color { mode: ColorMode::Cmyk, c: [0.0, 0.0, 0.0, 0.7], alpha: 1.0 };
    assert!(k.to_rgb().iter().any(|v| (v * 255.0 - (v * 255.0).round()).abs() > 0.05), "{:?} is on the 8-bit grid", k.to_rgb());
    let r = rasterize(&layout_with("H", font, k), &Affine::IDENTITY, PixelFormat::CMYKA8, AntiAlias::Sharp);
    let data = r.surface.read_region(r.rect);
    let drawn: Vec<&[f32; 5]> = data.as_chunks::<5>().0.iter().filter(|p| p[4] > 0.2).collect();
    assert!(drawn.len() > 1000, "{} pixels", drawn.len());
    assert!(drawn.iter().all(|p| p[0] < 0.01 && p[1] < 0.01 && p[2] < 0.01 && (p[3] - 0.7).abs() < 0.01), "{:?}", drawn.iter().find(|p| p[0] >= 0.01));
}

#[test]
fn svg_current_color_is_the_text_colour_unless_the_document_sets_one() {
    // `currentColor` with no `color` in the document paints the green text colour; a glyph
    // element's own `color` keeps its red.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let rect = format!(r#"<rect x="0" y="{}" width="{}" height="{}" fill="currentColor"/>"#, -u * 0.7, u * 0.7, u * 0.7);
    let unset = svg_doc(h, &rect);
    let own = format!(r#"<svg xmlns="http://www.w3.org/2000/svg"><g id="glyph{h}" color="red">{rect}</g></svg>"#);
    for (doc, want) in [(unset, [0.0, 1.0, 0.0]), (own, [1.0, 0.0, 0.0])] {
        let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, doc.as_bytes()))]);
        let px = pixels(&layout_with("H", font, Color::rgb(0.0, 1.0, 0.0)), PixelFormat::RGBA8);
        let solid: Vec<_> = px.iter().filter(|p| p[3] > 0.99).collect();
        assert!(solid.len() > 1000, "{} pixels", solid.len());
        assert!(solid.iter().all(|p| (0..3).all(|c| (p[c] - want[c]).abs() < 0.02)), "want {want:?}, got {:?}", solid.first());
    }
}

#[test]
fn no_anti_aliasing_overrides_a_documents_smoothed_shapes() {
    // The rectangle asks for smoothed edges itself; without anti-aliasing it still has none.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let body = format!(
        r#"<rect x="{}" y="{}" width="{}" height="{}" fill="red" fill-opacity="0.4" shape-rendering="geometricPrecision"/>"#,
        u * 0.013,
        -u * 0.71,
        u * 0.7,
        u * 0.7
    );
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, svg_doc(h, &body).as_bytes()))]);
    let r = rasterize(&layout_with("H", font, Color::BLACK), &Affine::IDENTITY, PixelFormat::RGBA8, AntiAlias::None);
    let data = r.surface.read_region(r.rect);
    let alpha: Vec<f32> = data.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    assert!(alpha.iter().filter(|a| (**a - 0.4).abs() < 0.02).count() > 1000, "the rectangle is missing");
    assert!(alpha.iter().all(|a| *a < 0.01 || (*a - 0.4).abs() < 0.02), "soft edge without anti-aliasing");
}

#[test]
fn an_svg_glyph_inside_defs_draws() {
    // The glyph's element sits in a `defs` and uses a gradient defined beside it: it draws in red,
    // not as the outline in the text colour.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let doc = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="red"/></linearGradient><g id="glyph{h}"><rect y="{}" width="{}" height="{}" fill="url(#g)"/></g></defs></svg>"#,
        -u * 0.7,
        u * 0.7,
        u * 0.7
    );
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, doc.as_bytes()))]);
    let px = pixels(&layout_with("H", font, Color::rgb(0.0, 1.0, 0.0)), PixelFormat::RGBA8);
    let red = px.iter().filter(|p| p[3] > 0.99 && p[0] > 0.98 && p[1] < 0.02).count();
    assert!(red > 1000, "{red} red pixels");
    assert!(px.iter().all(|p| p[3] < 0.01 || p[1] < 0.02), "the outline showed");
}

#[test]
fn an_svg_glyph_inside_defs_keeps_its_own_opacity() {
    // A style sheet gives every group half opacity: the glyph's group is drawn at that, not at
    // a quarter through a second group around it.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let doc = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><style>g {{ opacity: 0.5 }}</style><defs><g id="glyph{h}"><rect y="{}" width="{}" height="{}" fill="red"/></g></defs></svg>"#,
        -u * 0.7,
        u * 0.7,
        u * 0.7
    );
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, doc.as_bytes()))]);
    let px = pixels(&layout_with("H", font, Color::BLACK), PixelFormat::RGBA8);
    let half = px.iter().filter(|p| (p[3] - 0.5).abs() < 0.02).count();
    assert!(half > 1000, "{half} pixels at the group's opacity");
    assert!(px.iter().all(|p| p[3] < 0.52), "more opaque than the group");
}

#[test]
fn an_svg_glyphs_ink_stops_at_its_clip_path() {
    // Artwork millions of units past its clip would give an ink rectangle too large to draw; the
    // glyph's ink is what its clip leaves, and it draws.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let doc = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><clipPath id="c"><rect y="{}" width="{}" height="{}"/></clipPath><g id="glyph{h}" clip-path="url(#c)"><rect x="-1000000" y="-1000000" width="2000000" height="2000000" fill="red"/></g></svg>"#,
        -u * 0.7,
        u * 0.7,
        u * 0.7
    );
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, doc.as_bytes()))]);
    let ink = ink_rect(&layout_with("H", font.clone(), Color::BLACK), &Affine::IDENTITY);
    assert!(ink.width() < 100 && ink.height() < 100, "{ink:?}");
    let px = pixels(&layout_with("H", font, Color::BLACK), PixelFormat::RGBA8);
    let red = px.iter().filter(|p| p[3] > 0.99 && p[0] > 0.98 && p[1] < 0.02).count();
    assert!(red > 1000, "{red} red pixels");
}

#[test]
fn a_bare_stroked_path_glyph_keeps_its_whole_stroke() {
    // A stroke-only horizontal line, the glyph's own element: its ink is the stroke's width, not
    // the line's zero height, so it draws instead of falling back to the outline.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let doc = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><path id="glyph{h}" d="M0 {y} H {x}" stroke="red" stroke-width="{w}" fill="none"/></svg>"#,
        y = -u * 0.4,
        x = u * 0.7,
        w = u * 0.2
    );
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, doc.as_bytes()))]);
    let px = pixels(&layout_with("H", font, Color::rgb(0.0, 1.0, 0.0)), PixelFormat::RGBA8);
    let red = px.iter().filter(|p| p[3] > 0.99 && p[0] > 0.98 && p[1] < 0.02).count();
    // About 45 × 13 pixels of line; half the stroke cut off would leave under 400.
    assert!(red > 450, "{red} red pixels");
    assert!(px.iter().all(|p| p[3] < 0.01 || p[1] < 0.02), "the outline showed");
}

#[test]
fn a_bare_shape_glyph_does_not_take_a_style_sheets_group_rules() {
    // The style sheet paints groups red; the glyph is a bare path under the root, outside any
    // group, so it keeps the default black fill and no stroke.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let doc = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><style>g {{ fill: red; stroke: red; stroke-width: {w} }}</style><path id="glyph{h}" d="M0 {y} h {s} v {s} h -{s} z"/></svg>"#,
        w = u * 0.05,
        y = -u * 0.7,
        s = u * 0.7
    );
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, doc.as_bytes()))]);
    let px = pixels(&layout_with("H", font, Color::rgb(0.0, 1.0, 0.0)), PixelFormat::RGBA8);
    let black = px.iter().filter(|p| p[3] > 0.99 && p[0] < 0.02 && p[1] < 0.02 && p[2] < 0.02).count();
    assert!(black > 1000, "{black} black pixels");
    assert!(px.iter().all(|p| p[3] < 0.01 || p[0] < 0.02), "a group rule painted the glyph red");
}

#[test]
fn an_svg_glyphs_root_view_box_is_scaled_into_the_em() {
    // A square of 100 viewBox units filling the box draws as big as the same square set in em
    // units, not 100 font units wide.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let u = upem(inter);
    let boxed = |size: &str| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"{size}><g id="glyph{h}"><rect width="100" height="100" fill="red"/></g></svg>"#)
    };
    let sized = svg_doc(h, &format!(r#"<rect width="{u}" height="{u}" fill="red"/>"#));
    let ink = |doc: &str| {
        let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, doc.as_bytes()))]);
        ink_rect(&layout_with("H", font, Color::BLACK), &Affine::IDENTITY)
    };
    let sized = ink(&sized);
    assert!(sized.width() > 40, "{sized:?}");
    // Percentages are of the em square, as a size left out is.
    for size in ["", r#" width="100%" height="100%""#, r#" width="100%""#, r#" height="100%""#] {
        let boxed = ink(&boxed(size));
        assert!(boxed.width().abs_diff(sized.width()) <= 1 && boxed.height().abs_diff(sized.height()) <= 1, "{size}: {boxed:?} vs {sized:?}");
    }
}

#[test]
fn an_svg_document_is_charged_for_what_its_uses_expand_to() {
    let paths = r#"<path d="M0 0 L10 0 L10 10 Z"/>"#.repeat(100);
    let doc = |uses: usize| {
        let text = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><g id="p">{paths}</g></defs><g id="glyph1">{}</g></svg>"##,
            r##"<use href="#p"/>"##.repeat(uses)
        );
        crate::svg_glyphs::parse(text.as_bytes(), 1000, crate::svg_glyphs::NEUTRAL, false).map(|d| (text.len(), d.cost))
    };
    let (one_text, one) = doc(1).expect("parses");
    let (many_text, many) = doc(100).expect("parses");
    assert!(many_text < one_text * 2, "{one_text} vs {many_text}");
    assert!(many > one * 20, "{one} vs {many}");
}

#[test]
fn a_colour_glyph_render_is_not_known_without_painting_it() {
    // The colour glyphs' budgets are spent while they paint, so `renders` must not promise ink for them.
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let font = with_tables(inter, &[(*b"COLR", colr_v0(h, &[(h, 0)])), (*b"CPAL", cpal(&[RED]))]);
    let renders = |l: &TextLayout| crate::render::renders(l, &Affine::IDENTITY, PixelFormat::RGBA8, None);
    assert!(renders(&layout_with("H", inter.to_vec(), Color::BLACK)), "plain text is known to draw");
    assert!(!renders(&layout_with("H", font, Color::BLACK)));
}

/// [`pixels`] of a render given `pass_pixels` of cumulative work, which the colour glyphs' filters
/// and windows spend from what the plain passes leave.
fn pixels_within(l: &TextLayout, pass_pixels: u64) -> Vec<[f32; 4]> {
    let format = PixelFormat::RGBA8;
    let r = crate::render::rasterize_passes(l, &Affine::IDENTITY, format, AntiAlias::Sharp, None, true, pass_pixels).expect("within the budget");
    let data = r.surface.read_region(r.rect);
    data.as_chunks::<4>().0.to_vec()
}

/// A rectangle filtered by a morphology whose window is as wide as its filter region: about
/// 7.8 million pixel reads at the text sizes of these tests (64 px, 2048 units to the em).
fn costly(fill: &str) -> String {
    let u = upem(fonts::INTER_REGULAR.as_slice());
    format!(
        r##"<defs><filter id="f"><feMorphology operator="dilate" radius="{u}"/></filter></defs><rect y="{}" width="{}" height="{}" fill="{fill}" filter="url(#f)"/>"##,
        -u * 0.7,
        u * 0.7,
        u * 0.7
    )
}

/// What a budget of [`pixels_within`] leaves for one [`costly`] glyph's filters, but not for two.
const ONE_COSTLY_GLYPH: u64 = 12_000_000;

fn is_red(p: &&[f32; 4]) -> bool {
    p[3] > 0.99 && p[0] > 0.98 && p[1] < 0.02
}

fn is_green(p: &&[f32; 4]) -> bool {
    p[3] > 0.99 && p[1] > 0.98 && p[0] < 0.02 && p[2] < 0.02
}

#[test]
fn an_svg_glyph_is_not_refused_for_the_filters_of_other_glyphs_in_its_document() {
    // One document holds a plain red H and an I with a costly filter. Text set in H alone pays for
    // the H, so it draws red even when the budget is far below the I's filters.
    let inter = fonts::INTER_REGULAR.as_slice();
    let (h, i) = (gid(inter, 'H'), gid(inter, 'I'));
    let u = upem(inter);
    let doc = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><g id="glyph{h}"><rect y="{}" width="{}" height="{}" fill="red"/></g><g id="glyph{i}">{}</g></svg>"#,
        -u * 0.7,
        u * 0.7,
        u * 0.7,
        costly("blue")
    );
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h.min(i), h.max(i), doc.as_bytes()))]);
    let l = layout_with("H", font, Color::rgb(0.0, 1.0, 0.0));
    let px = pixels_within(&l, 3_000_000);
    assert!(px.iter().filter(is_red).count() > 1000, "the H was refused for the I's filters");
    assert!(px.iter().all(|p| p[3] < 0.01 || p[1] < 0.02), "the outline showed");
}

#[test]
fn svg_filter_work_is_spent_across_the_glyphs_of_a_layer() {
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let doc = svg_doc(h, &costly("red"));
    let font = with_tables(inter, &[(*b"SVG ", svg_table(h, h, doc.as_bytes()))]);
    let green = Color::rgb(0.0, 1.0, 0.0);
    // With the whole budget both glyphs draw in their own colours.
    let all = pixels_within(&layout_with("HH", font.clone(), green), crate::render::MAX_PASS_PIXELS);
    assert!(all.iter().filter(is_red).count() > 2000 && !all.iter().any(|p| is_green(&p)), "both glyphs draw red");
    // With room for the filters of one, the first draws and the second, which would have been
    // allowed the same again if the first's work were not charged, keeps its outline.
    let px = pixels_within(&layout_with("HH", font.clone(), green), ONE_COSTLY_GLYPH);
    let (red, outline) = (px.iter().filter(is_red).count(), px.iter().filter(is_green).count());
    assert!(red > 1000 && red * 3 < all.iter().filter(is_red).count() * 2, "{red} red pixels");
    assert!(outline > 500, "{outline} pixels of the second glyph's outline");
}

#[test]
fn a_refused_svg_glyph_keeps_its_colr_artwork_or_its_outline() {
    let inter = fonts::INTER_REGULAR.as_slice();
    let h = gid(inter, 'H');
    let svg = svg_table(h, h, svg_doc(h, &costly("red")).as_bytes());
    let green = Color::rgb(0.0, 1.0, 0.0);
    // The budget is below the glyph's filters.
    let refused = 3_000_000;
    let outline = with_tables(inter, &[(*b"SVG ", svg.clone())]);
    let px = pixels_within(&layout_with("H", outline, green), refused);
    assert!(
        px.iter().filter(is_green).count() > 300,
        "the glyph disappeared: {} green, {} drawn",
        px.iter().filter(is_green).count(),
        px.iter().filter(|p| p[3] > 0.0).count()
    );
    assert!(px.iter().all(|p| p[3] < 0.01 || is_green(&p) || p[1] > 0.5), "{:?}", px.iter().find(|p| p[3] > 0.01 && !is_green(p)));
    let colr = with_tables(inter, &[(*b"SVG ", svg), (*b"COLR", colr_v0(h, &[(h, 0)])), (*b"CPAL", cpal(&[BLUE]))]);
    let px = pixels_within(&layout_with("H", colr, green), refused);
    assert!(px.iter().filter(|p| p[3] > 0.99 && p[2] > 0.98 && p[0] < 0.02 && p[1] < 0.02).count() > 300, "the COLR glyph disappeared");
}
