use super::{FlatEdgeInput, flat_edge_fill, flat_edge_mask_supported};
use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

struct Scene {
    w: usize,
    h: usize,
    ch: usize,
    pixels: Vec<f32>,
    mask: Vec<bool>,
    bounds: Rect,
    alpha: Option<usize>,
    colours: [Vec<f32>; 2],
    direction: usize,
}

impl Scene {
    fn side(&self, x: usize, y: usize) -> usize {
        match self.direction {
            0 => usize::from(x >= 64),
            1 => usize::from(y >= 80),
            _ => usize::from(x as i32 - y as i32 + 16 >= 0),
        }
    }

    fn input(&self) -> FlatEdgeInput<'_> {
        FlatEdgeInput { width: self.w, height: self.h, channels: self.ch, pixels: &self.pixels, mask: &self.mask, bounds: self.bounds, alpha: self.alpha }
    }

    fn set(&mut self, x: usize, y: usize, value: &[f32]) {
        let start = (y * self.w + x) * self.ch;
        self.pixels[start..start + self.ch].copy_from_slice(value);
    }
}

fn scene(ch: usize, alpha: Option<usize>, direction: usize, reverse: bool) -> Scene {
    let mut s = Scene {
        w: 128,
        h: 160,
        ch,
        pixels: vec![0.0; 128 * 160 * ch],
        mask: vec![false; 128 * 160],
        bounds: Rect::EMPTY,
        alpha,
        colours: [vec![0.0; ch], vec![0.0; ch]],
        direction,
    };
    for c in 0..ch {
        s.colours[usize::from(reverse)][c] = (c + 1) as f32 / (ch + 3) as f32;
        s.colours[usize::from(!reverse)][c] = (ch + 1 - c) as f32 / (ch + 3) as f32;
    }
    if let Some(a) = alpha {
        s.colours[0][a] = 1.0;
        s.colours[1][a] = 1.0;
    }
    for y in 0..s.h {
        for x in 0..s.w {
            let hole = match direction {
                0 => (54..74).contains(&x) && (28..132).contains(&y),
                1 => (16..112).contains(&x) && (70..90).contains(&y),
                _ => (x as i32 - y as i32 + 16).abs() < 8 && (x as i32 + y as i32 - 144).abs() < 48,
            };
            s.mask[y * s.w + x] = hole;
            if hole {
                s.bounds = s.bounds.union(&Rect::new(x as i32, y as i32, x as i32 + 1, y as i32 + 1));
            }
            let mut colour = s.colours[s.side(x, y)].clone();
            if hole {
                colour[0] = 0.9375;
            }
            s.set(x, y, &colour);
        }
    }
    s
}

#[test]
fn flat_axis_and_diagonal_boundaries_follow_external_evidence_in_native_channels() {
    for (ch, alpha) in [(1, None), (3, None), (4, Some(3)), (5, Some(4))] {
        for direction in 0..3 {
            for reverse in [false, true] {
                let s = scene(ch, alpha, direction, reverse);
                let output = flat_edge_fill(&s.input(), &Interrupt::NONE).unwrap().expect("supported straight edge");
                for (i, (before, after)) in s.pixels.chunks_exact(ch).zip(output.chunks_exact(ch)).enumerate() {
                    let expected: &[f32] = if s.mask[i] { &s.colours[s.side(i % s.w, i / s.w)] } else { before };
                    assert_eq!(after, expected, "direction={direction} reverse={reverse} channels={ch} at {},{}", i % s.w, i / s.w);
                }
            }
        }
    }
}

#[test]
fn an_unmasked_endpoint_occluder_does_not_become_a_model_colour() {
    for red in [[0.875, 0.0625, 0.375, 1.0], [0.0625, 0.9375, 0.625, 1.0]] {
        let mut s = scene(4, Some(3), 0, false);
        for y in 100..s.h {
            for x in 62..66 {
                s.set(x, y, &red);
            }
        }
        let output = flat_edge_fill(&s.input(), &Interrupt::NONE).unwrap().expect("flat supported flanks and an exterior crossing");
        for (i, actual) in output.as_chunks::<4>().0.iter().enumerate() {
            let expected: &[f32] = if s.mask[i] { &s.colours[s.side(i % s.w, i / s.w)] } else { &s.pixels[i * 4..(i + 1) * 4] };
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn visible_t_junction_corner_and_third_flank_refuse_continuation() {
    for kind in 0..3 {
        let mut s = scene(4, Some(3), 0, false);
        for y in 80..140 {
            for x in 74..90 {
                let colour = if kind == 0 {
                    s.colours[0].clone()
                } else if kind == 1 {
                    vec![0.9375, 0.0625, 0.375, 1.0]
                } else if y < 100 {
                    continue;
                } else {
                    s.colours[0].clone()
                };
                s.set(x, y, &colour);
            }
        }
        assert!(flat_edge_fill(&s.input(), &Interrupt::NONE).unwrap().is_none(), "visible junction kind={kind}");
    }
}

#[test]
fn third_colour_in_the_evidence_ring_beside_the_body_but_outside_the_flank_strips_refuses_continuation() {
    // On the diagonal scene the ring above the hole's bounds lies along the boundary's body, yet
    // outside both vertical flank strips, so only the body check of `supported` can see it.
    let clean = scene(4, Some(3), 2, false);
    assert!(flat_edge_fill(&clean.input(), &Interrupt::NONE).unwrap().is_some());
    let mut s = scene(4, Some(3), 2, false);
    for y in 46..50 {
        for x in 66..70 {
            s.set(x, y, &[0.9375, 0.0625, 0.375, 1.0]);
        }
    }
    assert!(!s.bounds.contains(66, 46) && s.bounds.y0 > 50);
    assert!(flat_edge_fill(&s.input(), &Interrupt::NONE).unwrap().is_none());
}

#[test]
fn texture_gradient_and_single_flat_region_take_byte_identical_legacy_fallback() {
    for kind in 0..3 {
        let mut s = scene(3, None, 0, false);
        for y in 0..s.h {
            for x in 0..s.w {
                if s.mask[y * s.w + x] {
                    continue;
                }
                let value = match kind {
                    0 => [if (x + y) % 2 == 0 { 0.25 } else { 0.75 }, 0.5, 0.375],
                    1 => [x as f32 / s.w as f32, y as f32 / s.h as f32, 0.375],
                    _ => [0.375; 3],
                };
                s.set(x, y, &value);
            }
        }
        assert!(flat_edge_fill(&s.input(), &Interrupt::NONE).unwrap().is_none());
        let legacy = crate::inpaint::complete(s.w, s.h, s.ch, &s.pixels, &s.mask, &Default::default()).unwrap();
        // The fallback is assembled through the role-per-pixel entry point, not a second `complete` call.
        let roles: Vec<crate::inpaint::Px> = s.mask.iter().map(|&m| if m { crate::inpaint::Px::Hole } else { crate::inpaint::Px::Source }).collect();
        let actual = flat_edge_fill(&s.input(), &Interrupt::NONE)
            .unwrap()
            .unwrap_or_else(|| crate::inpaint::complete_masked(s.w, s.h, s.ch, &s.pixels, &roles, &Default::default(), &Interrupt::NONE).unwrap().unwrap());
        assert_eq!(actual, legacy, "fallback kind={kind}");
    }
}

#[test]
fn transparent_nonfinite_and_untrusted_alpha_cannot_establish_a_boundary() {
    for (x, y) in [(50, 80), (64, 80)] {
        for alpha in [0.0, 0.5, f32::NAN, f32::INFINITY] {
            let mut s = scene(4, Some(3), 0, false);
            s.pixels[(y * s.w + x) * 4 + 3] = alpha;
            assert!(flat_edge_fill(&s.input(), &Interrupt::NONE).unwrap().is_none(), "{x},{y} alpha={alpha}");
        }
    }
    let mut s = scene(4, Some(3), 0, false);
    s.alpha = Some(4);
    assert!(flat_edge_fill(&s.input(), &Interrupt::NONE).unwrap().is_none());
}

#[test]
fn exterior_crossings_and_connected_mask_are_required() {
    let mut s = scene(4, Some(3), 0, false);
    for y in [21..28, 132..139].into_iter().flatten() {
        for x in 54..74 {
            s.set(x, y, &[0.9375, 0.0625, 0.375, 1.0]);
        }
    }
    assert!(flat_edge_fill(&s.input(), &Interrupt::NONE).unwrap().is_none(), "flat flanks alone cannot invent the missing edge");
    let mut s = scene(4, Some(3), 0, false);
    for x in 54..74 {
        s.mask[80 * s.w + x] = false;
    }
    assert!(flat_edge_fill(&s.input(), &Interrupt::NONE).unwrap().is_none());
}

#[test]
fn clipped_broad_and_invalid_inputs_refuse_without_changes_and_cancel_is_observed() {
    let s = scene(4, Some(3), 0, false);
    let mut input = s.input();
    input.bounds = Rect::new(1, 28, 74, 132);
    assert!(flat_edge_fill(&input, &Interrupt::NONE).unwrap().is_none());
    let mut pixels = vec![0.0; 256 * 256 * 3];
    let mut mask = vec![false; 256 * 256];
    for y in 0..256 {
        for x in 0..256 {
            pixels[(y * 256 + x) * 3..(y * 256 + x + 1) * 3].fill(if x < 128 { 0.25 } else { 0.75 });
            mask[y * 256 + x] = (116..140).contains(&x) && (28..228).contains(&y);
        }
    }
    let broad = FlatEdgeInput { width: 256, height: 256, channels: 3, pixels: &pixels, mask: &mask, bounds: Rect::new(116, 28, 140, 228), alpha: None };
    assert!(flat_edge_fill(&broad, &Interrupt::NONE).unwrap().is_none(), "a supported but large continuation keeps the old path");
    input = s.input();
    input.width = usize::MAX;
    assert!(flat_edge_fill(&input, &Interrupt::NONE).unwrap().is_none());
    input = s.input();
    input.channels = 0;
    assert!(flat_edge_fill(&input, &Interrupt::NONE).unwrap().is_none());
    assert!(flat_edge_fill(&s.input(), &Interrupt::cancel_only(&|| true)).is_err());
}

#[test]
fn original_disconnected_support_is_not_joined_by_the_synthesis_halo() {
    let mut s = scene(4, Some(3), 0, false);
    let original_bounds = s.bounds;
    for y in 80..83 {
        for x in 54..74 {
            s.mask[y * s.w + x] = false;
        }
    }
    let hole = s.mask.clone();
    let mut domain = vec![false; hole.len()];
    for y in 0..s.h {
        for x in 0..s.w {
            if hole[y * s.w + x] {
                for yy in y.saturating_sub(2)..(y + 3).min(s.h) {
                    for xx in x.saturating_sub(2)..(x + 3).min(s.w) {
                        domain[yy * s.w + xx] = true;
                    }
                }
            }
        }
    }
    s.bounds = original_bounds.inflate(2);
    assert!(!flat_edge_mask_supported(s.w, s.h, &hole, s.bounds));
    assert!(flat_edge_mask_supported(s.w, s.h, &domain, s.bounds));
    s.mask = domain;
    assert!(flat_edge_fill(&s.input(), &Interrupt::NONE).unwrap().is_some(), "dilation alone used to admit the model");
    let continuous = scene(4, Some(3), 0, false);
    assert!(flat_edge_mask_supported(continuous.w, continuous.h, &continuous.mask, continuous.bounds));
    assert!(!flat_edge_mask_supported(usize::MAX, 2, &[], continuous.bounds));
    assert!(!flat_edge_mask_supported(continuous.w, continuous.h, &[], continuous.bounds));
    assert!(!flat_edge_mask_supported(continuous.w, continuous.h, &continuous.mask, Rect::new(0, 0, 193, 1)));
}
