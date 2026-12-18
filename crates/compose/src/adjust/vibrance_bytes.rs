//! Legacy Vibrance evaluated directly on stored sRGB bytes.
use super::{Transfer, VIBRANCE_BOOST, VIBRANCE_GREY, color, vibrance_modern, vibrance_px};
use photocraft_color::ColorMode;
use photocraft_doc::Adjustment;
use std::sync::LazyLock;

static DECODE: LazyLock<[f32; 256]> = LazyLock::new(|| std::array::from_fn(|i| Transfer::Srgb.decode(i as f32 / 255.0)));

fn encoded(x: f32) -> u8 {
    (Transfer::Srgb.encode(x.clamp(0.0, 1.0)).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

struct Encoder {
    threshold: [f32; 256],
    buckets: [(u8, u8); 4096],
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
    let buckets = std::array::from_fn(|i| (encoded(i as f32 / 4096.0), encoded((i + 1) as f32 / 4096.0)));
    Encoder { threshold, buckets }
});

impl Encoder {
    fn encode(&self, x: f32) -> u8 {
        let x = x.clamp(0.0, 1.0);
        let (mut lo, hi) = self.buckets[((x * 4096.0) as usize).min(4095)];
        while lo < hi && x >= self.threshold[usize::from(lo) + 1] {
            lo += 1;
        }
        lo
    }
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
        let table = |a| PAIRS.iter().map(|pair| pair.transform(v, a)).collect();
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

    pub fn pixel(&self, pixel: [u8; 4]) -> [u8; 4] {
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
        if self.v != 0.0 {
            let index = pair_index(mx, mn);
            let min_linear = self.decode[usize::from(mn)];
            let w = if self.v < 0.0 || r != mx { 0.0 } else { color::vibrance_skin(color::hsv_hue(l, self.decode[usize::from(mx)], min_linear)) };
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
        if self.s != 0.0 {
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
                            assert_eq!(fast.pixel([r, g, b, 127]), [expected[0], expected[1], expected[2], 127]);
                            assert_eq!(fast.pixel([r, g, b, 0]), [r, g, b, 0]);
                        }
                    }
                }
            }
        }
    }
}
