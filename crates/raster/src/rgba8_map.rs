//! Direct mapping for point operations that preserve the surface default.
use super::{PixelFormat, Surface, Tile, scratch};
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;
use std::sync::Arc;

impl Surface {
    /// Map complete stored RGBA8 tiles. The caller must ensure that mapping the
    /// default pixel leaves it unchanged, so unstored tiles need no work.
    pub fn map_stored_rgba8<M: FnMut(&mut [[u8; 4]])>(&mut self, mapper: impl Fn(&[[u8; 4]]) -> M + Sync) -> Result<(), String> {
        if self.format != PixelFormat::RGBA8 {
            return Err("expected an RGBA8 surface".into());
        }
        self.note_mutation();
        let visit = |tile: &mut Arc<Tile>| {
            if let Some(tile) = Arc::get_mut(tile) {
                let mut bytes = tile.bytes_mut();
                let pixels = bytes.as_chunks_mut::<4>().0;
                mapper(pixels)(pixels);
                drop(bytes);
                tile.scratch_health()
            } else {
                let data = {
                    let src = tile.try_bytes()?;
                    let mut map = mapper(src.as_chunks::<4>().0);
                    let mut dst = scratch::take_cap(src.len());
                    let (blocks, tail) = src.as_chunks::<256>();
                    for block in blocks {
                        let mut chunk = *block;
                        map(chunk.as_chunks_mut::<4>().0);
                        dst.extend_from_slice(&chunk);
                    }
                    let (pixels, trailing_bytes) = tail.as_chunks::<4>();
                    let start = dst.len();
                    dst.extend_from_slice(pixels.as_flattened());
                    map(dst[start..].as_chunks_mut::<4>().0);
                    dst.extend_from_slice(trailing_bytes);
                    dst
                };
                *tile = Arc::new(Tile::from_vec(data));
                Ok(())
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.tiles.par_iter_mut().try_for_each(|(_, tile)| visit(tile))
        }
        #[cfg(target_arch = "wasm32")]
        self.tiles.values_mut().try_for_each(visit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_geom::Rect;

    #[test]
    fn shared_and_unique_tiles_map_the_same_short_final_block() {
        let coord = Rect::new(0, 0, 1, 1).tiles().next().unwrap();
        let input: Vec<u8> = (0..267).map(|i| i as u8).collect();
        let mut unique = Surface::new(PixelFormat::RGBA8);
        unique.put_tiles([(coord, Arc::new(Tile::from_vec(input.clone())))]);
        let mut shared = unique.clone();
        let rotate = |[r, g, b, a]: [u8; 4]| [b, r, g, a];
        let map = |block: &mut [[u8; 4]]| block.iter_mut().for_each(|p| *p = rotate(*p));
        shared.map_stored_rgba8(|_| map).unwrap();
        unique.map_stored_rgba8(|_| map).unwrap();
        let actual = shared.tile(coord).unwrap().bytes();
        assert_eq!(&*actual, &*unique.tile(coord).unwrap().bytes());
        assert_eq!(&actual[264..], &input[264..]);
        assert_eq!(&actual[260..264], &rotate(input[260..264].try_into().unwrap()));
    }
}
