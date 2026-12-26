//! Asynchronous read-back of an external mask's coverage tiles (the GPU-commit prototype of
//! #17133): a stroke's coverage lives in the mask textures [`Compositor::stamp_dabs`] draws into,
//! and the CPU needs it as 64×64 tiles of `f32` to composite the stroke's pixels.
//!
//! [`MaskReadback::request`] records one copy per tile into a staging buffer (rows padded to the
//! 256-byte copy alignment: an R32F row of 64 is exactly that, an R16F row takes 128 of 256
//! bytes) and starts mapping it; [`MaskReadback::poll`] returns the tiles of the requests that
//! finished, in the order they were requested, converting R16F to `f32`. At most
//! [`MAX_IN_FLIGHT`] capped requests are out at once and as many idle buffers are kept for reuse
//! (each at most 4 MiB, 32 MiB together), so while no uncapped read-back is out the staging memory
//! stays within that: a new buffer is made only after idle ones make room for it, and a request
//! that [`MaskReadback::poll`] has taken to decode counts until it returns. The end of a stroke
//! asks for all it has left with [`MaskReadback::request_all`], which is not held to the count of
//! requests: the staging it takes follows the number of tiles it asks for (4 MiB per 256), and
//! at most [`MAX_IN_FLIGHT`] of their buffers are kept once returned. The handle is shared
//! (`Clone`): one thread may request while another polls, but only one thread polls at a time.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::{Compositor, LayerId, Unsupported};

/// Side of a tile, in pixels (the stroke buffer's `COV_TILE`).
pub const TILE: i32 = 64;
/// Bytes one tile takes in a staging buffer: 64 rows of 256.
const TILE_BYTES: u64 = 64 * 256;
/// Tiles one staging buffer holds (4 MiB).
pub const MAX_TILES_PER_BUFFER: usize = 256;
/// Capped requests ([`MaskReadback::request`]) in flight at most, and idle staging buffers kept.
/// [`MaskReadback::request_all`] is not held to this count.
pub const MAX_IN_FLIGHT: usize = 8;
/// Staging bytes the pool keeps, idle, and that capped requests hold with them: [`MAX_IN_FLIGHT`]
/// full buffers. Uncapped requests ([`MaskReadback::request_all`]) can exceed it while they are out.
const STAGING_LIMIT: u64 = MAX_IN_FLIGHT as u64 * MAX_TILES_PER_BUFFER as u64 * TILE_BYTES;

const PENDING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

/// One request, waiting to be returned.
struct Flight {
    /// `None` when no tile of the request has a texture: there is nothing to wait for.
    buffer: Option<wgpu::Buffer>,
    /// The tiles in the order asked for, each with its place in the buffer (`None`: no texture
    /// holds it, so it reads as zeros).
    keys: Vec<((i32, i32), Option<u32>)>,
    tag: u64,
    half: bool,
    state: Arc<AtomicU8>,
}

#[derive(Default)]
struct State {
    pool: Vec<wgpu::Buffer>,
    flights: VecDeque<Flight>,
    bytes: u64,
    /// Requests [`MaskReadback::poll`] has taken off `flights` and is still decoding, and their
    /// staging bytes: they are out until it returns their tiles.
    detached: usize,
    detached_bytes: u64,
}

impl State {
    /// Staging bytes held now: idle, in flight and being decoded.
    fn staging(&self) -> u64 {
        let live = self.flights.iter().filter_map(|f| f.buffer.as_ref()).map(wgpu::Buffer::size);
        self.pool.iter().map(wgpu::Buffer::size).chain(live).sum::<u64>() + self.detached_bytes
    }
}

/// A shared queue of coverage-tile read-backs.
#[derive(Clone, Default)]
pub struct MaskReadback {
    inner: Arc<Mutex<State>>,
}

impl MaskReadback {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Bytes copied back so far (staging bytes, padding included).
    pub fn bytes_requested(&self) -> u64 {
        self.state().bytes
    }

    /// Bytes of the staging buffers held now, idle, in flight and being decoded by `poll`.
    pub fn staging_bytes(&self) -> u64 {
        self.state().staging()
    }

    /// Requests made and not yet returned by [`poll`](Self::poll).
    pub fn in_flight(&self) -> usize {
        let s = self.state();
        s.flights.len() + s.detached
    }

    /// Ask for the coverage tiles `keys` (`(x / 64, y / 64)`) of `layer`'s external mask as they
    /// are after the stamps submitted so far (the copies go on the queue after them, so they see
    /// every stamp submitted before this call and none submitted after it). `tag` comes back
    /// with the tiles from [`poll`](Self::poll): the caller's note of when it asked (a stroke's
    /// push epoch). Takes the leading keys that fit one staging buffer
    /// while fewer than [`MAX_IN_FLIGHT`] requests are out, and returns how many that is (the
    /// caller asks for the rest later). A tile with no texture behind it reads as zeros. A layer
    /// without an external mask is an error: its tiles would read as zeros, as if nothing had
    /// been stamped.
    pub fn request(
        &self,
        comp: &Compositor,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layer: LayerId,
        keys: &[(i32, i32)],
        tag: u64,
    ) -> Result<usize, Unsupported> {
        self.request_limited((comp, device, queue), layer, keys, tag, true)
    }

    /// [`request`](Self::request) for every key, whatever is in flight: the end of a stroke needs
    /// all its tiles and has nothing else to wait on. Requests beyond [`MAX_IN_FLIGHT`] are made
    /// for it (at most [`MAX_TILES_PER_BUFFER`] tiles each, in a buffer rounded up to a power of
    /// two of at least 16 tiles), so the memory this takes is bounded by the tiles asked for.
    pub fn request_all(
        &self,
        comp: &Compositor,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layer: LayerId,
        keys: &[(i32, i32)],
        tag: u64,
    ) -> Result<(), Unsupported> {
        if !comp.has_external_mask(layer) {
            return Err(Unsupported("the layer has no external mask to read back".into()));
        }
        for chunk in keys.chunks(MAX_TILES_PER_BUFFER) {
            self.request_limited((comp, device, queue), layer, chunk, tag, false)?;
        }
        Ok(())
    }

    fn request_limited(
        &self,
        gpu: (&Compositor, &wgpu::Device, &wgpu::Queue),
        layer: LayerId,
        keys: &[(i32, i32)],
        tag: u64,
        capped: bool,
    ) -> Result<usize, Unsupported> {
        let (comp, device, queue) = gpu;
        if !comp.has_external_mask(layer) {
            return Err(Unsupported("the layer has no external mask to read back".into()));
        }
        let mut state = self.state();
        let take = keys.len().min(MAX_TILES_PER_BUFFER);
        if take == 0 || (capped && state.flights.len() + state.detached >= MAX_IN_FLIGHT) {
            return Ok(0);
        }
        let cells = comp.external_mask_cells(layer);
        let mut slots = Vec::with_capacity(take);
        let mut copies = Vec::new();
        for &key in keys.iter().take(take) {
            // In i64: a key near the i32 limit must read as absent, not overflow.
            let (x, y) = (i64::from(key.0) * i64::from(TILE), i64::from(key.1) * i64::from(TILE));
            let inside = |r: &super::Rect| {
                i64::from(r.x0) <= x && x + i64::from(TILE) <= i64::from(r.x1) && i64::from(r.y0) <= y && y + i64::from(TILE) <= i64::from(r.y1)
            };
            let held = cells.iter().find(|(r, _)| inside(r));
            slots.push((key, held.map(|_| copies.len() as u32)));
            if let Some((r, t)) = held {
                copies.push((*t, (x - i64::from(r.x0)) as u32, (y - i64::from(r.y0)) as u32));
            }
        }
        let half = copies.first().is_some_and(|(t, _, _)| t.format() == wgpu::TextureFormat::R16Float);
        let state_flag = Arc::new(AtomicU8::new(PENDING));
        let buffer = (!copies.is_empty()).then(|| {
            // A few sizes only, so that pooled buffers serve later requests.
            let need = copies.len().next_power_of_two().max(16) as u64 * TILE_BYTES;
            let pooled = state.pool.iter().enumerate().filter(|(_, b)| b.size() >= need).min_by_key(|(_, b)| b.size()).map(|(i, _)| i);
            let buffer = match pooled {
                Some(i) => state.pool.swap_remove(i),
                None => {
                    // Idle buffers too small for this request make room first, the smallest first.
                    while state.staging() + need > STAGING_LIMIT {
                        let Some(smallest) = state.pool.iter().enumerate().min_by_key(|(_, b)| b.size()).map(|(i, _)| i) else { break };
                        state.pool.swap_remove(smallest);
                    }
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("pc_mask_readback"),
                        size: need,
                        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                        mapped_at_creation: false,
                    })
                }
            };
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("pc_mask_readback") });
            for (i, (texture, x, y)) in copies.iter().enumerate() {
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d { x: *x, y: *y, z: 0 }, aspect: wgpu::TextureAspect::All },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &buffer,
                        layout: wgpu::TexelCopyBufferLayout { offset: i as u64 * TILE_BYTES, bytes_per_row: Some(256), rows_per_image: Some(TILE as u32) },
                    },
                    wgpu::Extent3d { width: TILE as u32, height: TILE as u32, depth_or_array_layers: 1 },
                );
            }
            queue.submit([encoder.finish()]);
            let size = copies.len() as u64 * TILE_BYTES;
            let flag = state_flag.clone();
            buffer.slice(0..size).map_async(wgpu::MapMode::Read, move |r| flag.store(if r.is_ok() { MAPPED } else { FAILED }, Ordering::Release));
            state.bytes += size;
            buffer
        });
        state.flights.push_back(Flight { buffer, keys: slots, tag, half, state: state_flag });
        Ok(take)
    }

    /// The tiles of the finished requests, oldest first and in the order each asked for them, as
    /// `COV_TILE`² values with the tag of their request. With `wait`, first waits up to that long
    /// for the work submitted so far; `None` only checks. A read-back the device failed is
    /// dropped (its tiles never arrive).
    pub fn poll(&self, device: &wgpu::Device, wait: Option<Duration>) -> Vec<((i32, i32), Vec<f32>, u64)> {
        // A timeout leaves its requests in flight for a later poll.
        let _ = device.poll(match wait {
            Some(timeout) => wgpu::PollType::Wait { submission_index: None, timeout: Some(timeout) },
            None => wgpu::PollType::Poll,
        });
        let ready = {
            let mut state = self.state();
            let mut ready = Vec::new();
            while state.flights.front().is_some_and(|f| f.buffer.is_none() || f.state.load(Ordering::Acquire) != PENDING) {
                let Some(flight) = state.flights.pop_front() else { break };
                // Still counted, with its buffer, until its tiles are returned below.
                state.detached += 1;
                state.detached_bytes += flight.buffer.as_ref().map_or(0, wgpu::Buffer::size);
                ready.push(flight);
            }
            ready
        };
        // Decoded without the lock, so that requests don't wait for it.
        let mut out = Vec::new();
        let mut idle = Vec::new();
        let (taken, taken_bytes) = (ready.len(), ready.iter().filter_map(|f| f.buffer.as_ref()).map(wgpu::Buffer::size).sum::<u64>());
        for flight in ready {
            let zeros = || vec![0.0f32; (TILE * TILE) as usize];
            let Some(buffer) = flight.buffer else {
                out.extend(flight.keys.iter().map(|(key, _)| (*key, zeros(), flight.tag)));
                continue;
            };
            // A buffer that failed to map is not reused.
            if flight.state.load(Ordering::Acquire) != MAPPED {
                continue;
            }
            let copies = flight.keys.iter().filter(|(_, slot)| slot.is_some()).count();
            if let Ok(view) = buffer.slice(0..copies as u64 * TILE_BYTES).get_mapped_range() {
                for (key, slot) in &flight.keys {
                    let Some(slot) = *slot else {
                        out.push((*key, zeros(), flight.tag));
                        continue;
                    };
                    let at = slot as usize * TILE_BYTES as usize;
                    let Some(tile) = view.get(at..at + TILE_BYTES as usize) else { continue };
                    let mut values = Vec::with_capacity((TILE * TILE) as usize);
                    for row in tile.as_chunks::<256>().0 {
                        if flight.half {
                            values.extend(row.as_chunks::<2>().0.iter().take(TILE as usize).map(|b| super::f16_to_f32(u16::from_le_bytes(*b))));
                        } else {
                            values.extend(row.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)));
                        }
                    }
                    out.push((*key, values, flight.tag));
                }
            }
            buffer.unmap();
            idle.push(buffer);
        }
        let mut state = self.state();
        state.detached -= taken;
        state.detached_bytes -= taken_bytes;
        state.pool.append(&mut idle);
        while state.pool.len() > MAX_IN_FLIGHT {
            let Some(smallest) = state.pool.iter().enumerate().min_by_key(|(_, b)| b.size()).map(|(i, _)| i) else { break };
            state.pool.swap_remove(smallest);
        }
        out
    }
}
