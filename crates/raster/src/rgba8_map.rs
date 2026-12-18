//! Direct mapping for point operations that preserve the surface default.
use super::{PixelFormat, Surface, Tile, scratch};
use rayon::prelude::*;
use std::sync::Arc;

impl Surface {
    /// Map complete stored RGBA8 tiles. The caller must ensure that mapping the
    /// default pixel leaves it unchanged, so unstored tiles need no work.
    pub fn map_stored_rgba8(&mut self, map: impl Fn([u8; 4]) -> [u8; 4] + Sync) -> Result<(), String> {
        if self.format != PixelFormat::RGBA8 {
            return Err("expected an RGBA8 surface".into());
        }
        self.note_mutation();
        self.tiles.par_iter_mut().try_for_each(|(_, tile)| {
            if let Some(tile) = Arc::get_mut(tile) {
                for pixel in tile.bytes_mut().as_chunks_mut::<4>().0 {
                    *pixel = map(*pixel);
                }
                tile.scratch_health()
            } else {
                let data = {
                    let src = tile.try_bytes()?;
                    let mut dst = scratch::take_cap(src.len());
                    // A complete 256-square RGBA8 tile is an exact multiple of 64 pixels.
                    for block in src.as_chunks::<256>().0 {
                        let mapped = block.as_chunks::<4>().0;
                        let mut chunk = [[0u8; 4]; 64];
                        for (out, pixel) in chunk.iter_mut().zip(mapped) {
                            *out = map(*pixel);
                        }
                        dst.extend_from_slice(chunk.as_flattened());
                    }
                    dst
                };
                *tile = Arc::new(Tile::from_vec(data));
                Ok(())
            }
        })
    }
}
