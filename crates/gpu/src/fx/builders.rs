use std::hash::{Hash, Hasher};
use std::sync::Arc;

use photocraft_compose::effects::{self as fx, BevelGeom, BevelPaint, FieldKind};
use photocraft_doc::{Bevel, BevelTechnique, BevelTexture, GlobalLight, Glow, GlowSource, GlowTechnique, Pattern, Satin, Shadow, StrokeFx};

use super::{B, GlowTaps, In, StrokeShape, contour_lut, offset, stage};
use crate::plan::{Kernel, stroke_widths};

/// A flag as the shaders read it: 1.0 or 0.0.
fn flag(v: bool) -> f32 {
    f32::from(u8::from(v))
}

impl B {
    /// Drop or Inner Shadow stages. Returns the number of maps written.
    pub(super) fn shadow(&mut self, s: &Shadow, (dx, dy): (f32, f32), inner: bool) -> usize {
        // shadow_map
        // #14933: a Size 1 inner shadow with Choke 0. `blur_kernel(1.0)` is the identity, and the
        // `× shape` step below would then remove the whole shadow, exactly as on the CPU. Both
        // compositors expand the inverted shape by the ¼–½–¼ taps instead
        // (`photocraft_compose::effects::size_one_kernel`, the kernel `shadow_map` applies).
        // #14934 / #14881: an Anti-aliased Inner or Drop Shadow takes the CPU's sub-pixel source
        // offset, on the CPU's gate only (`fx::aa_shift`: the Gaussian contour, and a Size and
        // Choke / Spread that leave the map a shift plus a blur that is not the identity). At a
        // Choke or Spread that dilates the CPU recomputes its dilation distance on the offset map
        // while this builder shifts the whole-pixel field of the unshifted shape, and at a blur of
        // width 1 the offset would be the whole map: both neighbours take no offset here — which
        // covers the Size 1 case above —, which is what keeps them equal on both compositors
        // (`anti_aliased_inner_shadow_gated_neighbours_match_the_cpu`,
        // `anti_aliased_drop_shadow_gated_neighbours_match_the_cpu`).
        let aa = fx::aa_shift(s.anti_alias, &s.contour, s.size, s.spread);
        let src = self.shift(In::Shape, dx + aa, dy + aa, if inner { 1.0 } else { 0.0 }, inner);
        let m = if inner && s.size == 1.0 && s.spread == 0.0 {
            self.conv(src, fx::size_one_kernel())
        } else {
            self.spread_blur(src, (s.size, s.spread), inner, dx, dy)
        };
        self.finish(m, None, false, &s.contour, inner, 0);
        1
    }

    /// `src` spread or choked by `spread` of `size`, then blurred by the rest.
    fn spread_blur(&mut self, src: In, (size, spread): (f32, f32), inner: bool, dx: f32, dy: f32) -> In {
        let (r, bw) = fx::spread_split(size, spread);
        let m = self.spread_mask(src, r, inner, dx, dy);
        self.blur(m, bw)
    }

    /// Spread or choke `src` by a whole-pixel radius before any blur.
    fn spread_mask(&mut self, src: In, r: f32, inner: bool, dx: f32, dy: f32) -> In {
        if r <= 0.0 {
            return src;
        }
        // The shifted map's distance field is the field shifted by the same whole pixels.
        let f = self.field(if inner { FieldKind::ChokeInside } else { FieldKind::StrokeOutside }, r);
        let d = if dx == 0.0 && dy == 0.0 {
            f
        } else {
            self.push(stage(Kernel::MShift, Some(f), None, [dx, dy, if inner { -0.5 } else { 1e10 }, 0.0], dx.abs().max(dy.abs()) as i32))
        };
        self.dilate(src, d, r)
    }

    /// Outer or Inner Glow stages, Precise or Softer. Returns the number of maps written.
    pub(super) fn glow(&mut self, g: &Glow, inner: bool) -> usize {
        // glow_map
        if fx::precise_inner_glow_uses_alpha(g, inner) {
            let d = self.field(FieldKind::Inside, g.size);
            let mut s = stage(Kernel::MGlow, Some(d), Some(In::Shape), [0.0, g.size + 1.0, 0.0, 0.0], 1);
            s.p1[0] = 1.0;
            s.p1[1] = fx::PRECISE_INNER_GLOW_ALPHA_OFFSET;
            s.p1[2] = fx::PRECISE_INNER_GLOW_PATCH_SLACK;
            s.p1[3] = fx::PRECISE_INNER_GLOW_PATCH_LIMIT;
            s.out = Some(0);
            self.stages.push(s);
            return 1;
        }
        let center = inner && g.source == GlowSource::Center;
        let m = match g.technique {
            GlowTechnique::Softer if inner && g.source == GlowSource::Edge && g.size == 1.0 && g.spread == 0.0 => {
                let src = self.shift(In::Shape, 0.0, 0.0, 0.0, true);
                self.conv(src, fx::size_one_kernel())
            }
            GlowTechnique::Precise => {
                let d = self.field(if inner { FieldKind::Inside } else { FieldKind::Outside }, g.size);
                // #24009: the solid part is whole pixels, as `spread_split` rounds it for Softer
                // and as the CPU's `glow_map` now does; the GPU must match it.
                let solid = (g.size * g.spread).round();
                let soft = (g.size + 1.0 - solid).max(1e-3);
                let alpha_distance_scale = fx::precise_outer_glow_alpha_distance_scale(g, inner);
                if alpha_distance_scale > 0.0 {
                    // Apply the contour in the same pass, before quantizing the final map.
                    let lut = fx::glow_paint_lut(g, inner);
                    let mut s = stage(Kernel::MGlow, Some(d), Some(In::Shape), [solid, soft, alpha_distance_scale, flag(lut.is_some())], 1);
                    s.lut = lut.map(Arc::new);
                    s.out = Some(0);
                    self.stages.push(s);
                    return 1;
                }
                let mut s = stage(Kernel::MGlow, Some(d), None, [solid, soft, 0.0, 0.0], 0);
                // 1 is the Inner Glow variant above.
                s.p1[0] = if fx::precise_outer_glow_spread_ramp(g, inner) { 2.0 } else { 0.0 };
                self.push(s)
            }
            GlowTechnique::Softer => {
                // Inner glows spread 1 - alpha.
                let src = self.shift(In::Shape, 0.0, 0.0, 0.0, inner);
                // #14950, #26289: apply the same Size 1 taps as the CPU after spread when the
                // rounded split leaves one pixel of falloff.
                if !inner && fx::outer_glow_size_one_remainder(g.size, g.spread) {
                    let (r, _) = fx::spread_split(g.size, g.spread);
                    let m = self.spread_mask(src, r, false, 0.0, 0.0);
                    self.conv(m, fx::size_one_kernel())
                } else {
                    self.spread_blur(src, (g.size, g.spread), inner, 0.0, 0.0)
                }
            }
        };
        // The same transfer as the CPU's `glow_map`, reach cap included (#11361).
        let taps = if fx::supersample_glow(g, inner) {
            GlowTaps::Subpixels
        } else if inner && fx::inner_glow_pixel_area(g) {
            GlowTaps::PixelArea
        } else {
            GlowTaps::Centre
        };
        self.finish_glow(m, fx::glow_paint_lut(g, inner), inner, center, taps);
        1
    }

    /// Satin stages. Returns the number of maps written.
    pub(super) fn satin(&mut self, s: &Satin) -> usize {
        // satin_map
        let (dx, dy) = offset(s.angle, fx::satin_distance(s));
        let kernel = if s.size == 1.0 { fx::size_one_kernel() } else { fx::tent_kernel(s.size) };
        // #14984: the CPU's Anti-aliased sub-pixel offset on both copies, on the CPU's gate.
        let aa = fx::satin_aa_shift(s.anti_alias, &s.contour, s.size);
        let a = self.shift(In::Shape, dx + aa, dy + aa, 0.0, false);
        let a = self.conv(a, kernel.clone());
        let c = self.shift(In::Shape, -dx + aa, -dy + aa, 0.0, false);
        let c = self.conv(c, kernel);
        self.finish_lut(a, Some(c), s.invert, fx::satin_lut(&s.contour), true, 0);
        1
    }

    /// Bevel and Emboss stages: the height map with its contour, texture and soften, then the shading. Returns the number of maps written.
    pub(super) fn bevel(&mut self, bv: &Bevel, light: &GlobalLight, patterns: &[Pattern], anchor: (f64, f64)) -> usize {
        // bevel_maps: a height map, then highlight and shadow shading.
        let g = fx::bevel_geom(bv);
        let mut h = self.bevel_height(bv, &g);
        if let Some(lut) = fx::bevel_contour_lut(bv) {
            // Contour element: the height through `bevel_contour_lut`.
            let mut st = stage(Kernel::MFinish, Some(h), None, [0.0, 0.0, 1.0, 0.0], 0);
            st.lut = Some(Arc::new(lut));
            h = self.push(st);
        }
        let mut textured = false;
        if let Some(t) = &bv.texture
            && let Some(pat) = photocraft_doc::pattern::find(patterns, &t.id, &t.name).filter(|p| p.is_paintable())
        {
            h = self.bevel_texture(h, bv, &g, t, pat, anchor);
            textured = true;
        }
        if bv.soften >= 1.0 {
            h = self.conv(h, fx::tent_kernel(bv.soften));
        }
        // #14841: the CPU's gradient filter for a measured textured bevel (`bevel_maps`).
        self.bevel_shading(h, bv, &g, light, textured && fx::bevel_texture_measured(bv, &g))
    }

    /// The bevel's height map: a tent blur of the shape for Smooth, distance ramps for the chisel techniques.
    fn bevel_height(&mut self, bv: &Bevel, g: &BevelGeom) -> In {
        if bv.technique == BevelTechnique::Smooth {
            return self.conv(In::Shape, fx::tent_kernel(g.width));
        }
        let paint = match g.paint {
            BevelPaint::Outer => 0.0,
            BevelPaint::Both => 1.0,
            BevelPaint::Inner => 2.0,
        };
        let size = bv.size.max(1.0);
        let [din, dout] = self.bevel_fields(size);
        let soft = g.chisel_soft > 0.0;
        let h = self.push(stage(Kernel::MBevelH, Some(din), Some(dout), [paint, size, flag(soft), 0.0], 0));
        // Only emboss styles blur a Chisel Soft ramp, as in `effects::bevel_height`.
        if soft && g.paint == BevelPaint::Both { self.conv(h, fx::tent_kernel(g.chisel_soft)) } else { h }
    }

    /// `h` with the Texture element's pattern luminance added.
    fn bevel_texture(&mut self, h: In, bv: &Bevel, g: &BevelGeom, t: &BevelTexture, pat: &Pattern, anchor: (f64, f64)) -> In {
        // Texture element: adds luminance × depth × gain to the height, placed as on the CPU.
        let gain = fx::bevel_texture_gain(bv, g);
        let pl = fx::bevel_texture_placement(bv, g, anchor, t);
        let (origin, cs, inv) = pl.parts();
        let mut st = stage(Kernel::MBevelTex, Some(h), None, [t.depth * gain, flag(t.invert), 0.0, 0.0], 0);
        st.p3 = [origin.0 as f32, origin.1 as f32, cs.0 as f32, cs.1 as f32];
        st.p4 = [inv as f32, pat.width as f32, pat.height as f32, 0.0];
        st.pattern = Some(pat.clone());
        self.push(st)
    }

    /// Highlight and shadow shading of height map `h` into maps 0 and 1. Returns 2.
    fn bevel_shading(&mut self, h: In, bv: &Bevel, g: &BevelGeom, light: &GlobalLight, smooth_gradient: bool) -> usize {
        let (angle, altitude) = if bv.use_global_light { (light.angle, light.altitude) } else { (bv.angle, bv.altitude) };
        let (sa, ca) = angle.to_radians().sin_cos();
        let (se, ce) = altitude.to_radians().sin_cos();
        let lut = contour_lut(&bv.gloss_contour).map(Arc::new);
        // Region for `fs_mbevelshade`: 0 inside, 1 outside, 2 emboss, 3 pillow emboss.
        let region = match g.paint {
            BevelPaint::Inner => 0.0,
            BevelPaint::Outer => 1.0,
            BevelPaint::Both if g.pillow => 3.0,
            BevelPaint::Both => 2.0,
        };
        let outer_reach = g.paint == BevelPaint::Outer && g.reach_past;
        // Where an irregular shape pixel (partially covered, or a bend of a curved or diagonal
        // edge) lies within `hard` px (a square window): one pass along the rows, one down the
        // columns, read by both shading stages.
        let hard = if outer_reach { g.reach_hard_radius } else { 0 };
        let partial = (hard > 0).then(|| {
            // The row pass also reads each window pixel's right and lower neighbour (its 2x2 block).
            let rows = self.push(stage(Kernel::MPartial, Some(In::Shape), None, [0.0, hard as f32, 0.0, 0.0], hard + 1));
            self.push(stage(Kernel::MPartial, Some(rows), None, [1.0, hard as f32, 0.0, 0.0], hard))
        });
        for (out, which) in [0.0, 1.0].into_iter().enumerate() {
            let mut s = stage(Kernel::MBevelShade, Some(h), partial, [ca * ce, -sa * ce, se, se], 1);
            s.p1 = [g.depth, region, which, flag(lut.is_some())];
            // p3.y: a measured textured bevel's smoothed gradient; p3.z: an inner bevel lit from
            // the horizon, which casts no shadow. p3.w: B marks the pixels where the reach is
            // withheld (an outer Smooth bevel past an anti-aliased or curved edge).
            s.p3 = [flag(outer_reach), flag(smooth_gradient), flag(g.paint == BevelPaint::Inner && fx::horizon_lit(altitude)), flag(partial.is_some())];
            s.lut = lut.clone();
            s.s = Some(In::Shape);
            s.out = Some(out);
            self.stages.push(s);
        }
        2
    }

    /// Stroke stages, the outside band into map 0 and the inside band into map 1. Returns 2.
    pub(super) fn stroke(&mut self, st: &StrokeFx, shape: StrokeShape) -> usize {
        // Stroke bands: map 0 outside, map 1 inside.
        let (in_w, out_w) = stroke_widths(st);
        if out_w > 0.0 {
            // Narrow strokes keep the fitted chamfer, wide ones the exact transform (#3646);
            // the CPU picks the same field by the same width (`stroke_outside_exact`).
            let kind = match (matches!(shape, StrokeShape::VectorOutline), fx::stroke_outside_exact(out_w)) {
                (true, true) => FieldKind::StrokeOutsideVector,
                (true, false) => FieldKind::StrokeOutsideVectorChamfer,
                (false, true) => FieldKind::StrokeOutsideExact,
                (false, false) => FieldKind::StrokeOutside,
            };
            self.stroke_band(kind, out_w, 0);
        }
        if in_w > 0.0 {
            let kind = if matches!(shape, StrokeShape::Raster) { FieldKind::StrokeInsideRaster } else { FieldKind::StrokeInside };
            self.stroke_band(kind, in_w, 1);
        }
        2
    }

    /// One stroke band of `width` from distance field `kind` into map `out`.
    fn stroke_band(&mut self, kind: FieldKind, width: f32, out: usize) {
        let d = self.field(kind, width);
        let mut s = stage(Kernel::MStroke, Some(d), None, [width, 0.0, 0.0, 0.0], 0);
        s.out = Some(out);
        self.stages.push(s);
    }

    /// A hash of the built stages and fields that keys the compiled program (never 0).
    pub(super) fn key(&self, maps: usize) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for s in &self.stages {
            (format!("{:?}", s.kernel), s.a, s.b, s.s, s.radius, s.out).hash(&mut h);
            for v in s.p0.iter().chain(&s.p1).chain(&s.p3).chain(&s.p4) {
                v.to_bits().hash(&mut h);
            }
            if let Some(p) = &s.pattern {
                (&p.id, &p.name, p.width, p.height).hash(&mut h);
                for (c, t) in p.surface.tiles() {
                    (c.tx, c.ty, Arc::as_ptr(t) as usize).hash(&mut h);
                }
            }
            if let Some(l) = &s.lut {
                for v in l.iter() {
                    v.to_bits().hash(&mut h);
                }
            }
        }
        (maps, &self.fields).hash(&mut h);
        h.finish() | 1
    }
}
