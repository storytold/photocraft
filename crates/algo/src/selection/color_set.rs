//! The distinct colours of a selection, gathered on every core for [`super::ColorMatcher`].

use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};

use crate::photo_util::{par_map, par_rows};

/// The set is split by hash, so each core adds to its own piece.
const SHARDS: usize = 64;
/// Parts read before their colours go into the set: bounds the colours waiting to be added.
const BATCH: usize = 32;
/// Colours a part remembers so that runs and small palettes are not sent to the set again.
const RECENT: usize = 1 << 10;

pub(super) const NO_MEMORY: &str = "not enough memory to index selection colors";
const TOO_MANY: &str = "the selection contains too many distinct colors to match; select a smaller area";

/// A colour's bits, with -0 as 0: equal keys are equal colours (or the same NaN).
type Key = u128;

fn key(c: [f32; 4]) -> Key {
    c.iter().fold(0, |k, v| (k << 32) | Key::from(if *v == 0.0 { 0 } else { v.to_bits() }))
}

fn color(k: Key) -> [f32; 4] {
    std::array::from_fn(|i| f32::from_bits((k >> (96 - 32 * i)) as u32))
}

fn mix(k: Key) -> u64 {
    let mut z = (k as u64) ^ ((k >> 64) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = mix(Key::from(self.0 ^ u64::from(*b)));
        }
    }
    fn write_u128(&mut self, k: Key) {
        self.0 = mix(k);
    }
}

type Shard = HashSet<Key, BuildHasherDefault<KeyHasher>>;

/// Takes the selected colours of one part (see [`super::ColorMatcher::from_parts`]).
pub struct ColorSink {
    shards: Vec<Vec<Key>>,
    recent: Vec<Option<Key>>,
    failed: bool,
}

impl ColorSink {
    fn new() -> Self {
        ColorSink { shards: vec![Vec::new(); SHARDS], recent: vec![None; RECENT], failed: false }
    }

    /// Adds one selected colour.
    #[inline]
    pub fn add(&mut self, c: [f32; 4]) {
        let k = key(c);
        let h = mix(k);
        // The set's table uses the low bits and the top seven; these are neither.
        let (Some(recent), Some(shard)) = (self.recent.get_mut((h >> 20) as usize % RECENT), self.shards.get_mut((h >> 40) as usize % SHARDS)) else {
            return;
        };
        if *recent == Some(k) {
            return;
        }
        *recent = Some(k);
        if shard.try_reserve(1).is_err() {
            self.failed = true;
            return;
        }
        shard.push(k);
    }
}

/// The distinct colours read so far, refused past `limit` of them.
pub(super) struct ColorSet {
    shards: Vec<Result<Shard, String>>,
    limit: usize,
}

impl ColorSet {
    pub(super) fn new(limit: usize) -> Self {
        ColorSet { shards: (0..SHARDS).map(|_| Ok(Shard::default())).collect(), limit }
    }

    /// Adds the colours of `parts` parts, read on every core.
    pub(super) fn read(&mut self, parts: usize, read: impl Fn(usize, &mut ColorSink) -> Result<(), String> + Sync) -> Result<(), String> {
        for first in (0..parts).step_by(BATCH) {
            let batch = par_map(BATCH.min(parts - first), |i| {
                let mut sink = ColorSink::new();
                read(first + i, &mut sink)?;
                if sink.failed { Err(NO_MEMORY.to_string()) } else { Ok(sink.shards) }
            });
            let batch = batch.into_iter().collect::<Result<Vec<_>, String>>()?;
            par_rows(&mut self.shards, 1, 1, |i, shard| {
                let [slot] = shard else { return };
                let Ok(seen) = slot else { return };
                for k in batch.iter().filter_map(|shards| shards.get(i)).flatten() {
                    if seen.len() == seen.capacity() && !seen.contains(k) && seen.try_reserve(1).is_err() {
                        *slot = Err(NO_MEMORY.into());
                        return;
                    }
                    seen.insert(*k);
                }
            });
            let mut total = 0;
            for shard in &self.shards {
                total += shard.as_ref().map_err(String::clone)?.len();
            }
            if total > self.limit {
                return Err(TOO_MANY.into());
            }
        }
        Ok(())
    }

    /// The colours, in no particular order.
    pub(super) fn into_colors(self) -> Result<Vec<[f32; 4]>, String> {
        let mut out = Vec::new();
        out.try_reserve_exact(self.shards.iter().flatten().map(HashSet::len).sum()).map_err(|_| NO_MEMORY)?;
        for shard in self.shards.into_iter().flatten() {
            out.extend(shard.into_iter().map(color));
        }
        Ok(out)
    }
}
