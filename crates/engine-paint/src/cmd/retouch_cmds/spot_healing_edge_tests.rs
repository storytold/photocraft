//! #12586: original synthetic flat-colour edges, blemishes and command/history controls.
use crate::{EngineError, Result, Session};
use photocraft_geom::Rect;
use serde_json::json;

const GRAY: [u8; 3] = [128, 128, 128];
const GREEN: [u8; 3] = [40, 160, 60];
const RED: [u8; 3] = [220, 30, 30];

fn fixture(w: u32, h: u32, depth: u32, color: impl Fn(i32, i32) -> [u8; 3]) -> Result<Session> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":w,"height":h,"depth":depth,"mode":"rgb","background":"#808080"}))?;
    s.execute("tools.setBrush", json!({"brush":{"smoothing":{"catchUpOnEnd":true}}}))?;
    s.edit("Synthetic fixture", |doc, active| {
        let bounds = doc.bounds();
        let layer = active.and_then(|id| doc.layer_mut(id)).ok_or_else(|| EngineError::Other("test fixture has no active layer".into()))?;
        let surface = layer.surface_mut().ok_or_else(|| EngineError::Other("test fixture needs pixels".into()))?;
        let format = surface.format();
        let mut data = Vec::new();
        for y in bounds.y0..bounds.y1 {
            for x in bounds.x0..bounds.x1 {
                let c = color(x, y);
                data.extend(photocraft_raster::from_rgba(&format, [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]));
            }
        }
        surface.write_region(bounds, &data);
        Ok(())
    })?;
    Ok(s)
}

fn rgb(s: &Session, x: i32, y: i32) -> Option<[u8; 3]> {
    let state = s.active()?;
    let p = state.doc.layer(state.active_layer?)?.surface()?.rgba(x, y);
    Some(std::array::from_fn(|c| (p[c] * 255.0).round().clamp(0.0, 255.0) as u8))
}
fn near(actual: [u8; 3], expected: [u8; 3], tolerance: u8) -> bool {
    actual.into_iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

#[test]
fn content_aware_stroke_retains_the_reported_flat_edge_as_one_undoable_step() {
    let mut s = fixture(800, 600, 8, |x, y| {
        if (395..405).contains(&x) && (350..600).contains(&y) {
            RED
        } else if x < 400 {
            GRAY
        } else {
            GREEN
        }
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    let count = s.active().unwrap().history.past_len();
    s.execute("paint.spotHealing", json!({"points":[[400,360],[400,480]],"size":40,"hardness":100,"type":"contentAware"})).unwrap();
    for y in [380, 420, 460] {
        for x in [404, 408, 412] {
            let p = rgb(&s, x, y).unwrap();
            assert!(near(p, GREEN, 10), "green side {x},{y}: {p:?}");
        }
    }
    for x in [380, 388, 396] {
        let p = rgb(&s, x, 380).unwrap();
        assert!(near(p, GRAY, 10), "gray side {x},380: {p:?}");
    }
    for y in 360..=480 {
        for x in 395..405 {
            let p = rgb(&s, x, y).unwrap();
            assert!(p[0] <= GRAY[0] + 10, "the removed red does not remain at {x},{y}: {p:?}");
        }
    }
    assert_eq!(rgb(&s, 450, 420), Some(GREEN));
    assert_eq!(rgb(&s, 400, 540), Some(RED), "outside the stroke remains untouched");
    assert_eq!(s.active().unwrap().history.past_len(), count + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Spot Healing Brush"));
    let after = s.active().unwrap().doc.clone();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.as_ref(), after.as_ref());
}

#[test]
fn a_flat_black_spot_still_heals_to_its_surroundings_at_every_rgb_depth() {
    for (w, h, x, y, depth) in [(800, 600, 200, 200, 8), (128, 128, 64, 64, 16), (128, 128, 64, 64, 32)] {
        let mut s = fixture(w, h, depth, |px, py| if (x - 10..x + 10).contains(&px) && (y - 10..y + 10).contains(&py) { [0; 3] } else { GRAY }).unwrap();
        let before = s.active().unwrap().doc.clone();
        let count = s.active().unwrap().history.past_len();
        s.execute("paint.spotHealing", json!({"points":[[x,y]],"size":40,"hardness":100,"type":"contentAware"})).unwrap();
        let p = rgb(&s, x, y).unwrap();
        assert!(near(p, GRAY, 1), "{depth}-bit flat fill: {p:?}");
        assert_eq!(s.active().unwrap().history.past_len(), count + 1);
        let after = s.active().unwrap().doc.clone();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
        s.execute("edit.redo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.as_ref(), after.as_ref());
    }
}

#[test]
fn an_independent_mirrored_edge_keeps_both_source_colours() {
    let (left, right, mark) = ([32, 96, 160], [208, 176, 64], [192, 16, 96]);
    for mirror in [false, true] {
        let map = |x| if mirror { 127 - x } else { x };
        let mut s = fixture(128, 112, 8, |x, y| {
            let x = map(x);
            if (62..66).contains(&x) && (20..100).contains(&y) {
                mark
            } else if x < 64 {
                left
            } else {
                right
            }
        })
        .unwrap();
        s.execute("paint.spotHealing", json!({"points":[[map(64),28],[map(64),84]],"size":20,"hardness":100,"type":"contentAware"})).unwrap();
        for y in [40, 56, 72] {
            for (x, expected) in [(58, left), (70, right)] {
                let p = rgb(&s, map(x), y).unwrap();
                assert!(near(p, expected, 10), "mirror={mirror}, {x},{y}: {p:?}");
            }
        }
        let surface = s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap();
        let mut pixels = vec![[0.0; 4]; 128 * 112];
        surface.read_rgba_into(Rect::new(0, 0, 128, 112), &mut pixels);
        assert!(pixels.iter().flatten().all(|v| v.is_finite()));
    }
}

#[test]
fn reconstructed_flat_edge_keeps_opacity_selection_and_one_undoable_write() {
    let (left, right, mark) = ([32, 96, 160], [208, 176, 64], [192, 16, 96]);
    for opacity in [50u32, 100] {
        let mut s = fixture(128, 112, 8, |x, y| {
            if (62..66).contains(&x) && (20..100).contains(&y) {
                mark
            } else if x < 64 {
                left
            } else {
                right
            }
        })
        .unwrap();
        s.execute("select.rect", json!({"x":64,"y":40,"width":10,"height":24})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let count = s.active().unwrap().history.past_len();
        s.execute("paint.spotHealing", json!({"points":[[64,28],[64,84]],"size":20,"hardness":100,"opacity":opacity,"type":"contentAware"})).unwrap();
        let expected =
            std::array::from_fn(|c| ((f64::from(mark[c]) * f64::from(100 - opacity) + f64::from(right[c]) * f64::from(opacity)) / 100.0).round() as u8);
        assert!(near(rgb(&s, 64, 56).unwrap(), expected, 1), "opacity={opacity}, expected{expected:?}");
        assert_eq!(rgb(&s, 63, 56), Some(mark), "outside the selection is not painted");
        assert_eq!(rgb(&s, 64, 72), Some(mark), "the selection also gates the stroke along its length");
        assert_eq!(rgb(&s, 90, 56), Some(right), "outside the stroke is untouched");
        assert_eq!(rgb(&s, 64, 98), Some(mark), "the unselected continuation past the stroke is untouched");
        assert_eq!(s.active().unwrap().history.past_len(), count + 1);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Spot Healing Brush"));
        let after = s.active().unwrap().doc.clone();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
        s.execute("edit.redo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.as_ref(), after.as_ref());
    }
}

/// What a stroke samples from the active layer, assembled the way `spot_heal_surface` does it.
struct Sampled {
    original: super::Surface,
    bounds: Rect,
    img: super::Region,
    stroke_cov: Vec<f32>,
    hole: Vec<bool>,
    domain: Vec<bool>,
    opacity: f32,
}

impl Sampled {
    fn new(s: &Session, params: &serde_json::Value) -> Self {
        let (stroke, _) = super::parse_brush(s, params, "paint.spotHealing").unwrap();
        let (bounds, cov) = super::coverage("paint.spotHealing", &stroke).unwrap();
        let state = s.active().unwrap();
        let original = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap().clone();
        let region = crate::content_sampling::sampling_window(bounds, state.doc.bounds());
        let img = super::Region::read(&original, region);
        let (w, h) = (img.width(), img.height());
        let mut stroke_cov = vec![0.0; w * h];
        let bw = bounds.width() as usize;
        for (index, &coverage) in cov.iter().enumerate() {
            let (x, y) = (bounds.x0 + (index % bw) as i32, bounds.y0 + (index / bw) as i32);
            if region.contains(x, y) {
                stroke_cov[img.index(x, y)] = coverage;
            }
        }
        let hole: Vec<_> = stroke_cov.iter().map(|coverage| *coverage > 0.0).collect();
        let domain = super::dilate(w, h, &hole, 2);
        Self { original, bounds, img, stroke_cov, hole, domain, opacity: stroke.brush.opacity }
    }

    fn input(&self) -> super::inpaint::FlatEdgeInput<'_> {
        let region = self.img.rect;
        let area = self.bounds.inflate(2).intersect(&region);
        super::inpaint::FlatEdgeInput {
            width: self.img.width(),
            height: self.img.height(),
            channels: self.img.ch,
            pixels: &self.img.data,
            mask: &self.domain,
            bounds: Rect::new(area.x0 - region.x0, area.y0 - region.y0, area.x1 - region.x0, area.y1 - region.y0),
            alpha: photocraft_paint::retouch::alpha_index(&self.original.format()),
        }
    }

    /// Oracle: patch completion, membrane and brush coverage, with no flat-edge step.
    /// This uses actual sampled pixels and coverage, not fitted output values.
    fn legacy(&self) -> super::Surface {
        let (w, h, ch, img) = (self.img.width(), self.img.height(), self.img.ch, &self.img);
        let filled = super::inpaint::complete(w, h, ch, &img.data, &self.domain, &super::CompleteParams::default())
            .unwrap_or_else(|| super::poisson::membrane_fill(w, h, ch, &img.data, &self.domain));
        let filled = super::Region { rect: img.rect, ch, data: filled };
        let healed = super::heal_region(&self.original.format(), &filled, img, &super::dilate(w, h, &self.hole, 1));
        let dmg = self.bounds.intersect(&img.rect);
        let dmg_cov: Vec<_> = (dmg.y0..dmg.y1).flat_map(|y| (dmg.x0..dmg.x1).map(move |x| (x, y))).map(|(x, y)| self.stroke_cov[img.index(x, y)]).collect();
        let mut expected = self.original.clone();
        let _ = super::apply_coverage(&mut expected, dmg, &dmg_cov, self.opacity, None, false, &healed, super::BlendMode::Normal);
        expected
    }
}

#[test]
fn strokes_without_two_flat_sides_keep_the_legacy_healing_pipeline() {
    let halves = |x: i32| if x < 64 { GRAY } else { GREEN };
    let dither = |c: [u8; 3], x: i32, y: i32| c.map(|v| v + ((x * 7 + y * 3) % 5 == 0) as u8);
    for kind in ["textured halves", "gradient", "one flat colour"] {
        let mut s = fixture(128, 112, 8, |x, y| {
            if (62..66).contains(&x) && (40..70).contains(&y) {
                return RED;
            }
            match kind {
                "textured halves" => dither(halves(x), x, y),
                "gradient" => [x as u8, y as u8, 96],
                _ => GRAY,
            }
        })
        .unwrap();
        let params = json!({"points":[[64,28],[64,84]],"size":20,"hardness":100,"type":"contentAware"});
        let sampled = Sampled::new(&s, &params);
        let expected = sampled.legacy();
        assert!(expected != sampled.original, "{kind}: the stroke heals something");
        s.execute("paint.spotHealing", params).unwrap();
        let state = s.active().unwrap();
        assert!(state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap() == &expected, "{kind}: exact legacy pixels");
    }
}

#[test]
fn sparse_dabs_joined_only_by_dilation_keep_the_legacy_healing_pipeline() {
    for (spacing, sparse) in [(250, true), (25, false)] {
        let mut s = fixture(128, 128, 8, |x, y| {
            if (62..66).contains(&x) && (20..100).contains(&y) {
                RED
            } else if x < 64 {
                GRAY
            } else {
                GREEN
            }
        })
        .unwrap();
        // The size4 anti-aliased tip covers8 rows, beyond its nominal diameter.
        // Command spacing250% gives10px between dabs: raw support has a2-row gap,
        // while the2px synthesis dilation joins it. Spacing is a percent, not a fraction.
        let params = json!({"points":[[64,30],[64,90]],"size":4,"hardness":100,"spacing":spacing,"type":"contentAware"});
        let (stroke, _) = super::parse_brush(&s, &params, "paint.spotHealing").unwrap();
        assert_eq!(stroke.brush.spacing, if sparse { 2.5 } else { 0.25 });
        let sampled = Sampled::new(&s, &params);
        let input = sampled.input();
        let (w, h, local) = (input.width, input.height, input.bounds);
        assert_eq!(super::inpaint::flat_edge_mask_supported(w, h, &sampled.hole, local), !sparse);
        assert!(super::inpaint::flat_edge_mask_supported(w, h, &sampled.domain, local), "the halo joins these dabs");
        assert!(
            super::inpaint::flat_edge_fill(&input, &photocraft_raster::Interrupt::NONE).unwrap().is_some(),
            "the dilated domain alone admits reconstruction"
        );
        let reconstructed = super::flat_spot_region(&input, &sampled.hole);
        if !sparse {
            assert!(reconstructed.is_some(), "continuous original support still opts in");
            continue;
        }

        let expected = sampled.legacy();
        let gap = (31..90).find(|&y| sampled.stroke_cov[sampled.img.index(64, y)] == 0.0).expect("actual uncovered inter-dab gap");
        let state = s.active().unwrap();
        let before = state.doc.clone();
        let count = state.history.past_len();
        s.execute("paint.spotHealing", params).unwrap();
        let state = s.active().unwrap();
        assert_eq!(state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap(), &expected, "disconnected support retains exact legacy pixels");
        assert!(reconstructed.is_none(), "disconnected original support cannot opt in");
        assert_eq!(rgb(&s, 64, gap), Some(RED), "an uncovered gap is not painted");
        assert_eq!(rgb(&s, 90, 60), Some(GREEN), "outside stroke coverage is unchanged");
        assert_eq!(state.history.past_len(), count + 1);
        let after = state.doc.clone();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
        s.execute("edit.redo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.as_ref(), after.as_ref());
    }
}
