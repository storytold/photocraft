//! Hue/Saturation for stored, unselected RGBA8 pixels.
use super::{color, colorize_saturation, hue_range_tables, hue_saturation_in, lut, range_lightness, rgb_to_hsl};
use photocraft_doc::Adjustment;

fn byte(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

#[derive(Clone, Copy)]
struct Extrema {
    low: f32,
    high: f32,
    low_byte: u8,
    high_byte: u8,
}

impl Extrema {
    fn new((low, high): (f32, f32)) -> Self {
        Self { low, high, low_byte: byte(low), high_byte: byte(high) }
    }

    /// In each open sixth of the hue circle only one channel interpolates. The
    /// other two store the same endpoint bytes for every hue in this sector.
    fn rgb(self, hue: f32) -> [u8; 3] {
        // A 1/256-turn bin that touches a sixth-turn boundary uses all three
        // original float expressions. In every other bin even the nearest
        // endpoint is at least 1/768 turn from that boundary, well outside
        // the rounding of the +/- 1/3 channel offsets.
        const SECTORS: [u8; 257] = {
            let mut bins = [6; 257];
            let mut i = 0;
            while i < 256 {
                let lo = 6 * i;
                let hi = 6 * (i + 1);
                if lo % 256 != 0 && lo / 256 == hi / 256 {
                    bins[i] = (lo / 256) as u8;
                }
                i += 1;
            }
            bins
        };
        let rising = |t| byte(self.low + (self.high - self.low) * 6.0 * t);
        let falling = |t| byte(self.low + (self.high - self.low) * (2.0 / 3.0 - t) * 6.0);
        let (lo, hi) = (self.low_byte, self.high_byte);
        match SECTORS[(hue * 256.0) as usize] {
            0 => [hi, rising(hue), lo],
            1 => [falling(hue + 1.0 / 3.0), hi, lo],
            2 => [lo, hi, rising(hue - 1.0 / 3.0)],
            3 => [lo, falling(hue), hi],
            4 => [rising((hue + 1.0 / 3.0) - 1.0), lo, hi],
            5 => [hi, lo, falling(hue - 1.0 / 3.0)],
            _ => color::normalized_hue_rgb(hue, self.low, self.high).map(byte),
        }
    }
}

/// The master adjustment has only 256 possible lightened samples. Its output
/// extrema depend on the darkest and brightest of those samples.
pub struct ByteHue {
    hue: f32,
    saturation: f32,
    lightness: f32,
    colorize: bool,
    ranges: Option<[Vec<f32>; 3]>,
    light: [f32; 256],
    extrema: Vec<Extrema>,
}

impl ByteHue {
    pub fn prepare(adj: &Adjustment) -> Option<Self> {
        let Adjustment::HueSaturation { hue, saturation, lightness, colorize, ranges, .. } = adj else { return None };
        let s = colorize_saturation((*saturation / 100.0).clamp(-1.0, 1.0), *lightness / 100.0, *colorize, None);
        let l = (*lightness / 100.0).clamp(-1.0, 1.0);
        let light: [f32; 256] = std::array::from_fn(|i| {
            let x = i as f32 / 255.0;
            if l > 0.0 { x + (1.0 - x) * l } else { x * (1.0 + l) }
        });
        let ranges = (!*colorize && ranges.iter().any(|r| !r.is_neutral())).then(|| hue_range_tables(ranges));
        let mut extrema = Vec::new();
        if !*colorize && ranges.is_none() {
            extrema.reserve_exact(256 * 257 / 2);
            for (i, &max) in light.iter().enumerate() {
                for &min in &light[..=i] {
                    let (_, saturation, lightness) = rgb_to_hsl([max, min, min]);
                    let saturation = color::scale_saturation(saturation, s).clamp(0.0, 1.0);
                    extrema.push(Extrema::new(if saturation <= 0.0 { (lightness, lightness) } else { color::hsl_extrema(saturation, lightness) }));
                }
            }
        }
        Some(Self { hue: *hue, saturation: s, lightness: l, colorize: *colorize, ranges, light, extrema })
    }

    /// Look for repeated visible RGB values in short windows across this block.
    /// Several hits justify probing the palette. Transparent samples contribute
    /// no evidence, and a hash collision alone cannot count as a repeat.
    pub fn use_palette(block: &[[u8; 4]]) -> bool {
        let mut seen = [u32::MAX; 32];
        let mut hits = 0;
        for window in block.chunks(1024) {
            let start = window.len().saturating_sub(16) / 2;
            for &px in window[start..].iter().take(16) {
                if px[3] == 0 {
                    continue;
                }
                let rgb = u32::from_le_bytes(px) & 0x00ff_ffff;
                let slot = &mut seen[(rgb.wrapping_mul(0x9e37_79b1) >> 27) as usize];
                if *slot == rgb {
                    hits += 1;
                    if hits == 3 {
                        return true;
                    }
                }
                *slot = rgb;
            }
        }
        false
    }

    /// Keep a small palette per tile. Hue/Saturation preserves alpha, so two
    /// samples of the same RGB colour can share a result at any nonzero opacity.
    pub fn mapper(&self) -> impl FnMut([u8; 4]) -> [u8; 4] + '_ {
        let mut palette = [(u32::MAX, 0u32); 256];
        move |px| {
            if px[3] == 0 {
                return px;
            }
            let packed = u32::from_le_bytes(px);
            let rgb = packed & 0x00ff_ffff;
            let index = (rgb.wrapping_mul(0x9e37_79b1) >> 24) as usize;
            let entry = &mut palette[index];
            if entry.0 != rgb {
                *entry = (rgb, u32::from_le_bytes(self.pixel(px)) & 0x00ff_ffff);
            }
            (entry.1 | (packed & 0xff00_0000)).to_le_bytes()
        }
    }

    #[inline]
    pub fn pixel(&self, px: [u8; 4]) -> [u8; 4] {
        let [r, g, b, a] = px;
        if a == 0 {
            return px;
        }
        let rgb = if self.extrema.is_empty() {
            let c = [r, g, b].map(|v| f32::from(v) / 255.0);
            let (dh, ds, dl) = self.ranges.as_ref().map_or((0.0, 0.0, 0.0), |t| {
                let h = rgb_to_hsl(c).0;
                (lut(&t[0], h), lut(&t[1], h), lut(&t[2], h))
            });
            let out = hue_saturation_in(c, self.hue + dh, self.saturation, ds.clamp(-1.0, 1.0), self.lightness, self.colorize, None);
            (if dl == 0.0 { out } else { range_lightness(out, dl) }).map(byte)
        } else {
            let mx = usize::from(r.max(g).max(b));
            let mn = usize::from(r.min(g).min(b));
            let extrema = self.extrema[mx * (mx + 1) / 2 + mn];
            if extrema.low == extrema.high {
                [extrema.low_byte; 3]
            } else {
                let [r, g, b] = [r, g, b].map(|c| self.light[usize::from(c)]);
                let max = self.light[mx];
                let d = max - self.light[mn];
                let sector = if r == max {
                    let h = (g - b) / d;
                    if h < 0.0 { h + 6.0 } else { h }
                } else if g == max {
                    (b - r) / d + 2.0
                } else {
                    (r - g) / d + 4.0
                };
                let h = sector / 6.0 + self.hue / 360.0;
                extrema.rgb(color::wrap_turn(h))
            }
        };
        let [r, g, b] = rgb;
        [r, g, b, a]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Buffer, adjust};
    use photocraft_color::ColorMode;
    use photocraft_doc::adjust::HueRange;
    use photocraft_geom::Rect;

    #[test]
    fn palette_selection_distinguishes_adjacent_blocks_and_ignores_hidden_rgb() {
        let noise: Vec<_> = (0..4096u32)
            .map(|i| {
                let [r, g, b, _] = i.wrapping_mul(0x9e37_79b1).to_le_bytes();
                [r, g, b, 255]
            })
            .collect();
        let repeated: Vec<_> = (0..4096).map(|i| [33, (i % 4) as u8, 55, (i % 251 + 1) as u8]).collect();
        let clear = vec![[33, 44, 55, 0]; 4096];
        let mixed = [noise.as_slice(), repeated.as_slice(), clear.as_slice(), noise.as_slice()].concat();
        assert_eq!(mixed.chunks(4096).map(ByteHue::use_palette).collect::<Vec<_>>(), [false, true, false, false]);
    }

    #[test]
    fn byte_sectors_match_float_interpolation_at_boundaries_and_between_them() {
        for (lo, hi) in [(0.0, 1.0), (0.5 / 255.0, 254.5 / 255.0), (0.31, 0.47), (0.71, 0.93)] {
            let ex = Extrema::new((lo, hi));
            let turns = (0..=65536).map(|i| i as f32 / 65536.0).chain((0..=6).map(|i| i as f32 / 6.0));
            for h in turns.flat_map(|h| [h.next_down(), h, h.next_up()]).filter(|v| (0.0..=1.0).contains(v)) {
                assert_eq!(ex.rgb(h), color::normalized_hue_rgb(h, lo, hi).map(byte), "{h} {lo} {hi}");
            }
        }
    }

    #[test]
    fn bounded_turn_matches_remainder_at_wrap_boundaries() {
        for n in -3..=3 {
            let x = n as f32;
            for h in [x.next_down(), x, x.next_up(), -0.0] {
                assert_eq!(color::wrap_turn(h).to_bits(), h.rem_euclid(1.0).to_bits());
            }
        }
    }

    #[test]
    fn prepared_hues_match_the_buffer_at_byte_precision() {
        let pixels: Vec<_> = (0..=255u8)
            .flat_map(|r| {
                (0..=255u8).step_by(7).flat_map(move |g| {
                    let b = r.wrapping_mul(139).wrapping_add(g);
                    [[r, g, b, 255], [b, r, g, 93], [g, b, r, 0], [g, r, r, 7], [r, r, r, 243]]
                })
            })
            .collect();
        for (h, s, l, colorize, range) in [
            (30., 25., -10., false, false),
            (-170., -55., 28., false, false),
            (100., 100., 0., false, false),
            (0., -100., 100., false, false),
            (57., 60., -13., true, false),
            (150., 65., 15., false, true),
        ] {
            let mut ranges = HueRange::defaults();
            if range {
                ranges[1].hue = 27.;
                ranges[1].saturation = -43.;
                ranges[1].lightness = 21.;
            }
            let adj = Adjustment::HueSaturation { hue: h, saturation: s, lightness: l, colorize, ranges, inactive: None };
            let fast = ByteHue::prepare(&adj).unwrap();
            let mut buf = Buffer { rect: Rect::new(0, 0, pixels.len() as i32, 1), px: pixels.iter().map(|p| p.map(|c| f32::from(c) / 255.)).collect() };
            adjust::apply_in(&adj, &mut buf, adjust::Transfer::Srgb, None, ColorMode::Rgb);
            let mut cached = fast.mapper();
            for (&input, general) in pixels.iter().zip(&buf.px) {
                assert_eq!(cached(input), fast.pixel(input));
                let mut different_alpha = input;
                different_alpha[3] = !different_alpha[3];
                assert_eq!(cached(different_alpha), fast.pixel(different_alpha));
                assert_eq!(fast.pixel(input), general.map(|x| (x.clamp(0., 1.) * 255. + 0.5) as u8), "{input:?} {adj:?}");
            }
        }
    }
}
