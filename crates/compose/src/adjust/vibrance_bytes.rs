//! Legacy Vibrance evaluated directly on stored sRGB bytes.
use super::{Transfer, VIBRANCE_BOOST, VIBRANCE_GREY, color, vibrance_modern, vibrance_px};
use photocraft_color::ColorMode;
use photocraft_doc::Adjustment;
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;
use std::sync::LazyLock;

static DECODE: LazyLock<[f32; 256]> = LazyLock::new(|| std::array::from_fn(|i| Transfer::Srgb.decode(i as f32 / 255.0)));

fn encoded(x: f32) -> u8 {
    (Transfer::Srgb.encode(x.clamp(0.0, 1.0)).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

struct Encoder {
    threshold: [f32; 256],
    first_bucket: u32,
    buckets: Vec<(u8, u8)>,
}

static ENCODER: LazyLock<Encoder> = LazyLock::new(|| {
    let threshold = std::array::from_fn(|i| {
        let (mut lo, mut hi) = (0, 1.0f32.to_bits());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if usize::from(encoded(f32::from_bits(mid))) < i {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        f32::from_bits(lo)
    });
    let first_bucket = threshold[1].to_bits() >> 15;
    let buckets = (first_bucket..=(1.0f32.to_bits() >> 15))
        .map(|key| {
            let bits = key << 15;
            (encoded(f32::from_bits(bits)), encoded(f32::from_bits(bits | 0x7fff)))
        })
        .collect();
    Encoder { threshold, first_bucket, buckets }
});

impl Encoder {
    fn encode(&self, x: f32) -> u8 {
        if x.is_nan() || x <= 0.0 {
            return 0;
        }
        let key = x.min(1.0).to_bits() >> 15;
        if key < self.first_bucket {
            return 0;
        }
        let (mut lo, hi) = self.buckets[(key - self.first_bucket) as usize];
        while lo < hi && x >= self.threshold[usize::from(lo) + 1] {
            lo += 1;
        }
        lo
    }
}

// For a red maximum, the hue quotient lies in [-1, 1].
fn red_hue([r, g, b]: [f32; 3], mn: f32) -> f32 {
    let q = (g - b) / (r - mn);
    (if q < 0.0 { q + 6.0 } else { q }) * 60.0
}

struct Pair {
    t: f32,
    shape: f32,
    p: f32,
    q: f32,
    mx: f32,
    mn: f32,
}

fn pair_index(mx: u8, mn: u8) -> usize {
    let m = usize::from(mx);
    m * m.saturating_sub(1) / 2 + usize::from(mn)
}

static PAIRS: LazyLock<Vec<Pair>> = LazyLock::new(|| {
    let mut pairs = Vec::with_capacity(32640);
    for mx in 1..256 {
        for mn in 0..mx {
            let (mx, mn) = (DECODE[mx], DECODE[mn]);
            let t = 1.0 - mn / mx;
            let shape = t * (1.0 - t) * (2.0 - t + t * t) * mx * (1.0 - mx).max(0.0);
            // Keep the powers separate: the scalar path multiplies left-to-right.
            pairs.push(Pair { t, shape, p: t.powf(VIBRANCE_BOOST[2]), q: (1.0 - t).powf(VIBRANCE_BOOST[3]), mx, mn });
        }
    }
    pairs
});

impl Pair {
    fn transform(&self, v: f32, a: f32) -> (f32, f32) {
        let Self { t, shape, p, q, mx, mn } = *self;
        let (t2, v2) = if v < 0.0 {
            let a = -v;
            (t * (1.0 - a / 4.0) * (1.0 - a + a * t * (1.0 + t) / 2.0), mx - a * shape)
        } else {
            let [c0, c1, _, _, r0, ra, rt] = VIBRANCE_BOOST;
            let boost = (c0 * a + c1 * a * a) * p * q * ((r0 + ra * a + rt * (1.0 - t)) * (1.0 - mx).max(0.0)).exp();
            ((t * (1.0 + boost)).min(1.0), mx + v / 4.0 * shape)
        };
        let m2 = v2 * (1.0 - t2);
        (m2, (v2 - m2) / (mx - mn))
    }
}

pub struct ByteVibrance {
    v: f32,
    s: f32,
    gain: f32,
    gray: [u8; 256],
    normal: Vec<(f32, f32)>,
    skin: Vec<(f32, f32)>,
    decode: &'static [f32; 256],
    encoder: &'static Encoder,
    pairs: &'static [Pair],
}

impl ByteVibrance {
    pub fn prepare(adj: &Adjustment, large: bool) -> Option<Self> {
        let Adjustment::Vibrance { vibrance, saturation, temperature, tint, use_legacy } = *adj else { return None };
        if temperature != 0.0 || tint != 0.0 || vibrance_modern::applies(vibrance, saturation, use_legacy, None, ColorMode::Rgb) {
            return None;
        }
        let (v, s) = (vibrance / 100.0, saturation / 100.0);
        let gain = color::skin_gain(v);
        let gray = std::array::from_fn(|i| (vibrance_px([i as f32 / 255.0; 3], v, s, Transfer::Srgb, 1.0)[0] * 255.0 + 0.5) as u8);
        let table = |a| {
            #[cfg(not(target_arch = "wasm32"))]
            let iter = PAIRS.par_iter();
            #[cfg(target_arch = "wasm32")]
            let iter = PAIRS.iter();
            iter.map(|pair| pair.transform(v, a)).collect()
        };
        Some(Self {
            v,
            s,
            gain,
            gray,
            normal: if large && v != 0.0 { table(v) } else { Vec::new() },
            skin: if large && v > 0.0 { table(gain) } else { Vec::new() },
            decode: &DECODE,
            encoder: &ENCODER,
            pairs: if v == 0.0 { &[] } else { &PAIRS },
        })
    }

    pub fn map_block(&self, pixels: &mut [[u8; 4]]) {
        match (self.v.partial_cmp(&0.0), self.s != 0.0) {
            (Some(std::cmp::Ordering::Less), true) => self.map::<-1, true>(pixels),
            (Some(std::cmp::Ordering::Less), false) => self.map::<-1, false>(pixels),
            (Some(std::cmp::Ordering::Equal), true) => self.map::<0, true>(pixels),
            (Some(std::cmp::Ordering::Equal), false) => self.map::<0, false>(pixels),
            (_, true) => self.map::<1, true>(pixels),
            (_, false) => self.map::<1, false>(pixels),
        }
    }

    fn map<const SIGN: i8, const SAT: bool>(&self, pixels: &mut [[u8; 4]]) {
        for pixel in pixels {
            *pixel = self.pixel::<SIGN, SAT>(*pixel);
        }
    }

    #[inline]
    fn pixel<const SIGN: i8, const SAT: bool>(&self, pixel: [u8; 4]) -> [u8; 4] {
        let [r, g, b, alpha] = pixel;
        if alpha == 0 {
            return pixel;
        }
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        if mx == mn {
            let y = self.gray[mx as usize];
            return [y, y, y, alpha];
        }
        let mut l = [r, g, b].map(|c| self.decode[c as usize]);
        if SIGN != 0 {
            let index = pair_index(mx, mn);
            let min_linear = self.decode[usize::from(mn)];
            let w = if SIGN < 0 || r != mx { 0.0 } else { color::vibrance_skin(red_hue(l, min_linear)) };
            let cached = if w == 0.0 {
                self.normal.get(index)
            } else if w == 1.0 {
                self.skin.get(index)
            } else {
                None
            };
            let (m2, k) = cached.copied().unwrap_or_else(|| self.pairs[index].transform(self.v, self.v * (1.0 - w) + self.gain * w));
            l = l.map(|x| m2 + (x - min_linear) * k);
        }
        if SAT {
            let gray = VIBRANCE_GREY[0] * l[0] + VIBRANCE_GREY[1] * l[1];
            l = l.map(|x| gray + (1.0 + self.s) * (x - gray));
        }
        let [r, g, b] = l.map(|x| self.encoder.encode(x));
        [r, g, b, alpha]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encoder_matches_transfer_at_every_boundary_and_across_domain() {
        for x in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, 1.0f32.next_up(), 1.0, 1.0f32.next_down()] {
            assert_eq!(ENCODER.encode(x), encoded(x));
        }
        for key in ENCODER.first_bucket..=(1.0f32.to_bits() >> 15) {
            let x = f32::from_bits(key << 15);
            for sample in [x.next_down(), x, x.next_up()] {
                assert_eq!(ENCODER.encode(sample), encoded(sample));
            }
        }
        for &t in &ENCODER.threshold {
            for x in [t.next_down(), t, t.next_up()] {
                assert_eq!(ENCODER.encode(x), encoded(x));
            }
        }
        for i in 0..=65535 {
            let x = i as f32 / 65535.0;
            assert_eq!(ENCODER.encode(x), encoded(x));
        }
    }

    #[test]
    fn red_hue_matches_general_hue_for_red_maxima() {
        for r in 1..256 {
            for g in 0..=r {
                for b in 0..=r {
                    if g == r && b == r {
                        continue;
                    }
                    let l = [DECODE[r], DECODE[g], DECODE[b]];
                    let mn = l[1].min(l[2]);
                    assert_eq!(red_hue(l, mn).to_bits(), color::hsv_hue(l, l[0], mn).to_bits());
                }
            }
        }
    }

    #[test]
    fn byte_vibrance_matches_scalar_across_hue_sectors_and_slider_signs() {
        for (v, s) in [(40., 20.), (-60., 0.), (0., -35.), (100., -100.)] {
            let adj = Adjustment::Vibrance { vibrance: v, saturation: s, temperature: 0., tint: 0., use_legacy: true };
            let fast = ByteVibrance::prepare(&adj, true).unwrap();
            for a in 0..=255u8 {
                for b in 0..=a {
                    for c in [a, b, a.midpoint(b)] {
                        for [r, g, b] in [[a, b, c], [b, a, c], [b, c, a], [a, c, b], [c, b, a], [c, a, b]] {
                            let expected =
                                vibrance_px([r, g, b].map(|x| f32::from(x) / 255.), v / 100., s / 100., Transfer::Srgb, 1.).map(|x| (x * 255. + 0.5) as u8);
                            let mut block = [[r, g, b, 127], [r, g, b, 0]];
                            fast.map_block(&mut block);
                            assert_eq!(block, [[expected[0], expected[1], expected[2], 127], [r, g, b, 0]]);
                        }
                    }
                }
            }
        }
    }
}
