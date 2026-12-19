//! Destructive RGB tones on native 16-bit tiles. The command's integer path uses
//! unquantized compositor tables, then rounds once when storing each result.
use std::sync::Arc;

use photocraft_color::{ColorMode, PixelFormat};
use photocraft_compose::adjust;
use photocraft_doc::{Adjustment, adjust::ToneSpace};
use photocraft_raster::Surface;

/// Minimum stored tiles needed to amortize building 65,536-entry 16-bit LUTs.
/// Single-tile edits stay on the bounded tile path (which still reuses prepared tables).
const MIN_TABLE_TILES: usize = 2;

pub(super) fn apply(s: &mut Surface, adj: &Adjustment, selection: Option<&Surface>, mode: ColorMode) -> Result<bool, String> {
    if selection.is_some()
        || mode != ColorMode::Rgb
        || s.format() != PixelFormat::RGBA16
        || !matches!(adj, Adjustment::Levels { space: ToneSpace::Rgb, .. } | Adjustment::Curves { space: ToneSpace::Rgb, .. })
        || s.default_bytes()[6..] != [0, 0]
    {
        return Ok(false);
    }
    if s.tile_count() == 0 {
        return Ok(true);
    }
    if s.tile_count() < MIN_TABLE_TILES {
        return Ok(false);
    }
    let tables = adjust::rgb16_tone_tables(adj);
    s.map_stored_rgba16(|px| map_pixel(px, &tables))?;
    Ok(true)
}

#[inline]
fn map_pixel(mut px: [u8; 8], tables: &[Arc<[u16]>; 3]) -> [u8; 8] {
    if px[6] != 0 || px[7] != 0 {
        for (sample, table) in px.as_chunks_mut::<2>().0.iter_mut().zip(tables) {
            *sample = table[usize::from(u16::from_ne_bytes(*sample))].to_ne_bytes();
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::SampleType;
    use photocraft_geom::{TILE_SIZE, TileCoord};
    use serde_json::json;

    #[test]
    fn native_tones_match_the_float_path_for_every_word_and_preserve_clear_tiles() {
        let fmt = PixelFormat::RGBA16;
        let r = TileCoord::containing(-TILE_SIZE, 0).rect();
        let mut source = Surface::new(fmt);
        let mut data = Vec::new();
        for v in 0..=u16::MAX {
            let channels = [v, v.reverse_bits(), v.wrapping_mul(37), if v % 19 == 0 { 0 } else { v.wrapping_add(1) }];
            data.extend(channels.map(|c| f32::from(c) / 65535.0));
        }
        source.write_region(r, &data);
        let clear = TileCoord::containing(0, 0);
        source.put_tiles([(clear, source.solid_tile(&[0.0; 4]))]);
        let mut soft = Surface::new(PixelFormat::GRAY8);
        soft.fill_rect(r, &[0.35]);
        for (name, params) in [
            ("levels", json!({"inBlack": 18, "gamma": 1.3, "inWhite": 229})),
            ("curves", json!({"points": [[0, 12], [128, 190], [255, 240]], "blue": [[0, 32], [255, 211]]})),
        ] {
            let adj = crate::adjust_params::from_params(name, &params, None, ColorMode::Rgb).unwrap();
            for selection in [None, Some(&soft)] {
                let mut expected = source.clone();
                let out = super::super::adjusted_region(&source, r, &adj, selection, ColorMode::Rgb, &|buf| {
                    adjust::apply_in(&adj, buf, adjust::Transfer::for_document(ColorMode::Rgb, SampleType::U16), None, ColorMode::Rgb);
                });
                expected.write_region(r, &out);
                let mut got = source.clone();
                super::super::adjust_surface(&mut got, &adj, selection, ColorMode::Rgb).unwrap();
                assert_eq!(got.content_bounds(), expected.content_bounds());
                assert_eq!(got.tile_count(), expected.tile_count());
                for (coord, tile) in expected.tiles() {
                    assert!(got.tile(*coord).unwrap() == tile, "{name} {coord:?}");
                }
            }
        }
    }
    #[test]
    fn mapping_a_sparse_surface_preserves_holes_hidden_rgb_and_shared_tiles() {
        let fmt = PixelFormat::RGBA16;
        let a = TileCoord::containing(-TILE_SIZE, 0);
        let b = TileCoord::containing(3 * TILE_SIZE, 0);
        let clear = TileCoord::containing(5 * TILE_SIZE, TILE_SIZE);
        let hole = TileCoord::containing(TILE_SIZE, 0);
        let mut s = Surface::with_default(fmt, &[0.2, 0.1, 0.3, 0.0]);
        let shared = s.solid_tile(&[0.3, 0.6, 0.2, 0.5]);
        s.put_tiles([(a, shared.clone()), (b, shared), (clear, s.solid_tile(&[0.7, 0.2, 0.9, 0.0]))]);
        let hidden = s.tile(clear).unwrap().clone();
        let count = s.tile_count();
        let adj = crate::adjust_params::from_params("levels", &json!({"gamma": 1.6}), None, ColorMode::Rgb).unwrap();
        let expected = super::super::adjusted_region(&s, a.rect(), &adj, None, ColorMode::Rgb, &|buf| {
            adjust::apply_in(&adj, buf, adjust::Transfer::Srgb, None, ColorMode::Rgb);
        });
        let mut reference = Surface::new(fmt);
        reference.write_region(a.rect(), &expected);
        assert_eq!(apply(&mut s, &adj, None, ColorMode::Rgb), Ok(true));
        assert_eq!(s.tile_count(), count);
        assert!(s.tile(hole).is_none());
        assert!(Arc::ptr_eq(s.tile(a).unwrap(), s.tile(b).unwrap()));
        assert!(s.tile(a) == reference.tile(a));
        assert!(s.tile(clear) == Some(&hidden));
    }

    #[test]
    fn single_tile_edits_stay_on_the_bounded_path() {
        let mut one_tile = Surface::new(PixelFormat::RGBA16);
        let c0 = TileCoord::new(0, 0);
        let c1 = TileCoord::new(1, 0);
        let samples = [0u16, 1, 2, 3, 17, 255, 256, 4095, 32768, 65534, 65535];
        let alphas = [0u16, 1, 128, 32768, 65535];
        for (y, &a) in alphas.iter().enumerate() {
            for (x, &v) in samples.iter().enumerate() {
                let g = samples[(x + y) % samples.len()];
                let b = samples[(x * 3 + y) % samples.len()];
                one_tile.write_pixel(x as i32, y as i32, &[f32::from(v) / 65535.0, f32::from(g) / 65535.0, f32::from(b) / 65535.0, f32::from(a) / 65535.0]);
            }
        }
        for (name, params) in [
            ("levels", json!({"inBlack": 5, "gamma": 1.4, "inWhite": 240, "red": {"inBlack": 12, "gamma": 0.85}, "blue": {"outBlack": 8}})),
            ("curves", json!({"points": [[0, 6], [64, 90], [192, 220], [255, 250]], "green": [[0, 0], [128, 100], [255, 255]]})),
        ] {
            let adj = crate::adjust_params::from_params(name, &params, None, ColorMode::Rgb).unwrap();
            let mut single = one_tile.clone();
            assert_eq!(apply(&mut single, &adj, None, ColorMode::Rgb), Ok(false), "{name}: single tile must route to bounded path");
            super::super::adjust_surface(&mut single, &adj, None, ColorMode::Rgb).unwrap();

            let mut two = one_tile.clone();
            two.put_tiles([(c1, two.solid_tile(&[0.2, 0.4, 0.6, 1.0]))]);
            assert_eq!(two.tile_count(), MIN_TABLE_TILES);
            assert_eq!(apply(&mut two, &adj, None, ColorMode::Rgb), Ok(true), "{name}: two tiles must route to tone16");

            assert_eq!(&*single.tile(c0).unwrap().bytes(), &*two.tile(c0).unwrap().bytes(), "{name}: adding a second tile must leave tile 0 bytes identical");
        }
    }
}
