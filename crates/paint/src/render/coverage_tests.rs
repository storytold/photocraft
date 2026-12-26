use super::*;

use std::collections::{HashMap, HashSet};

#[test]
fn coverage_only_keeps_the_formatted_pencil_tip_without_color_tiles() {
    let mut brush = BrushSettings { aliased: true, hardness: 1.0, size: 9.0, pressure_size: false, ..Default::default() };
    brush.color_dynamics.enabled = true;
    let format = Some(PixelFormat::RGBA32F);
    let mut paint = StrokeRenderer::new(&brush, format, 1.0);
    let mut coverage = StrokeRenderer::for_coverage(&brush, format, 1.0);
    let points = [StrokePoint::new(12.4, 8.4, 1.0)];
    for renderer in [&mut paint, &mut coverage] {
        renderer.push(&points);
        renderer.finish();
    }

    let area = Rect::new(0, 0, 24, 24);
    assert_eq!(coverage.coverage_in(area), paint.coverage_in(area));
    assert_eq!((area.x0..area.x1).filter(|&x| coverage.coverage_at(x, 8) > 0.0).count(), 5, "the 32-bit Pencil tip stays narrow");
    assert!(paint.cov.tiles.values().any(|tile| !tile.col.is_empty()), "ordinary paint still stores dab colour");
    assert!(coverage.cov.tiles.values().all(|tile| tile.col.is_empty()), "coverage needs no dab colours");
}

#[test]
fn packed_tile_coordinates_round_trip_without_collisions() {
    let values = [i32::MIN, i32::MIN + 1, -1_000_003, -1, 0, 1, 1_000_003, i32::MAX - 1, i32::MAX];
    let coords: Vec<_> = values.iter().flat_map(|&x| values.iter().map(move |&y| (x, y))).collect();
    let keys: HashSet<_> = coords.iter().copied().map(tile_key).collect();
    assert_eq!(keys.len(), coords.len());
    for coord in coords {
        assert_eq!(tile_coords(tile_key(coord)), coord);
    }
}

struct DabInput {
    rect: Rect,
    vals: Vec<f32>,
    ceil: f32,
    color: Option<Vec<f32>>,
    depth: Option<Vec<f32>>,
}

fn serial(map: &mut CoverageMap, dab: &DabInput) {
    if dab.rect.is_empty() {
        return;
    }
    map.bounds = map.bounds.union(&dab.rect);
    let (x0, y0) = (dab.rect.x0.div_euclid(COV_TILE), dab.rect.y0.div_euclid(COV_TILE));
    let (x1, y1) = ((dab.rect.x1 - 1).div_euclid(COV_TILE), (dab.rect.y1 - 1).div_euclid(COV_TILE));
    let w = dab.rect.width() as usize;
    let values = DabValues { vals: &dab.vals, rect: dab.rect, w, ceil: dab.ceil, color: dab.color.as_deref(), depth: dab.depth.as_deref(), nc: map.nc };
    let keys = (y0..=y1).flat_map(|ty| {
        (x0..=x1).map(move |tx| {
            let tr = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE).intersect(&dab.rect);
            ((tx, ty), tr)
        })
    });
    map.accumulate_serial(keys.filter(|(_, tr)| values.touches(*tr)), values);
}

fn pixel_index(rect: Rect, x: i32, y: i32) -> usize {
    (y - rect.y0) as usize * rect.width() as usize + (x - rect.x0) as usize
}

fn make_dab(rect: Rect, seed: usize, color: bool, depth: bool) -> DabInput {
    let w = rect.width() as usize;
    let h = rect.height() as usize;
    let n = w * h;
    let vals = (0..n).map(|i| if (i + seed).is_multiple_of(11) { 0.0 } else { (((i * 7 + seed * 3) % 13) as f32 + 1.0) / 17.0 }).collect();
    let colors = color.then(|| vec![seed as f32 / 10.0, 0.75]);
    let depths = depth.then(|| (0..n).map(|i| ((i * 3 + seed * 2) % 17) as f32 / 16.0).collect());
    DabInput { rect, vals, ceil: if seed.is_multiple_of(2) { 0.72 } else { 0.93 }, color: colors, depth: depths }
}

#[derive(Default)]
struct OraclePixel {
    cov: f32,
    color: [f32; 2],
    has_color: bool,
    depth: Option<f32>,
}

fn apply_oracle(oracle: &mut HashMap<(i32, i32), OraclePixel>, dab: &DabInput) {
    for y in dab.rect.y0..dab.rect.y1 {
        for x in dab.rect.x0..dab.rect.x1 {
            let i = pixel_index(dab.rect, x, y);
            let v = dab.vals[i];
            if v <= 0.0 {
                continue;
            }
            let p = oracle.entry((x, y)).or_default();
            if let Some(depth) = dab.depth.as_ref().and_then(|d| d.get(i)) {
                p.depth = Some(p.depth.map_or(*depth, |old| old.max(*depth)));
            }
            let old = p.cov;
            let new = if dab.ceil > old { old + v * (dab.ceil - old) } else { old };
            if let Some(color) = &dab.color {
                let (under_a, w) = if dab.ceil > old { (old / dab.ceil, v) } else { (1.0, if old > 0.0 { v * dab.ceil.max(0.0) / old } else { 0.0 }) };
                let k = if old > 0.0 { w / (w + under_a * (1.0 - w)) } else { 1.0 };
                for (channel, out) in p.color.iter_mut().enumerate() {
                    let under = if old > 0.0 { *out / old } else { 0.0 };
                    *out = (under + (color[channel] - under) * k) * new;
                }
                p.has_color = true;
            }
            p.cov = new;
        }
    }
}

#[test]
fn overlapping_accumulation_matches_dense_pixel_oracle_and_serial_path() {
    let mut zero_only = make_dab(Rect::new(384, 0, 386, 2), 6, true, true);
    zero_only.vals.fill(0.0);
    let dabs = [
        make_dab(Rect::new(-67, -3, 68, 67), 1, false, false),     // crosses negative and positive tile edges
        make_dab(Rect::new(-70, -130, 260, 195), 3, false, false), // coverage-only update in parallel
        make_dab(Rect::new(-70, -130, 260, 195), 2, true, true),   // lazily enables colour and depth across more tiles
        make_dab(Rect::new(61, 57, 121, 103), 8, false, false),    // coverage-only update on tiles with colour and depth
        make_dab(Rect::new(62, 60, 70, 68), 3, true, true),
        make_dab(Rect::new(-70, 64, -63, 70), 4, false, true), // depth continues after coverage ceiling
        make_dab(Rect::new(192, 0, 193, 1), 5, true, true),    // revisit an existing tile
        zero_only,                                             // all-zero tile must be skipped
    ];
    let mut actual = CoverageMap::new(2);
    let mut expected_serial = CoverageMap::new(2);
    let mut oracle = HashMap::new();
    let mut bounds = Rect::default();
    for dab in &dabs {
        actual.accumulate(dab.rect, &dab.vals, dab.ceil, dab.color.as_deref(), dab.depth.as_deref());
        serial(&mut expected_serial, dab);
        apply_oracle(&mut oracle, dab);
        bounds = bounds.union(&dab.rect);
    }

    assert_eq!(actual.bounds(), bounds);
    assert_eq!(actual.bounds(), expected_serial.bounds());
    let expected_dirty: HashSet<_> = expected_serial.dirty.iter().copied().collect();
    assert_eq!(actual.take_dirty().into_iter().collect::<HashSet<_>>(), expected_dirty);
    assert_eq!(expected_serial.take_dirty().into_iter().collect::<HashSet<_>>(), expected_dirty);

    let tile_coords_actual: HashSet<_> = actual.tiles.keys().copied().map(tile_coords).collect();
    assert_eq!(tile_coords_actual, expected_dirty);
    assert!(!tile_coords_actual.contains(&(6, 0))); // the zero-only tile was never allocated
    assert!(tile_coords_actual.len() >= 16);

    for y in -130..195 {
        for x in -70..260 {
            let i = pixel_index_for_tile(x, y);
            let tx = x.div_euclid(COV_TILE);
            let ty = y.div_euclid(COV_TILE);
            let a = actual.tiles.get(&tile_key((tx, ty)));
            let b = expected_serial.tiles.get(&tile_key((tx, ty)));
            if let (Some(a), Some(b)) = (a, b) {
                assert_eq!(a.cov[i].to_bits(), b.cov[i].to_bits(), "coverage at ({x}, {y})");
                assert_eq!(a.depth.get(i).map(|v| v.to_bits()), b.depth.get(i).map(|v| v.to_bits()), "depth at ({x}, {y})");
                assert_eq!(
                    a.col.get(i * 2..i * 2 + 2).map(|s| [s[0].to_bits(), s[1].to_bits()]),
                    b.col.get(i * 2..i * 2 + 2).map(|s| [s[0].to_bits(), s[1].to_bits()]),
                    "color at ({x}, {y})"
                );
            } else {
                assert!(a.is_none() && b.is_none());
            }
            let p = oracle.get(&(x, y));
            let expected_cov = p.map_or(0.0, |p| p.cov);
            assert_eq!(actual.get(x, y).to_bits(), expected_cov.to_bits(), "dense oracle coverage at ({x}, {y})");
            let expected_depth = p.and_then(|p| p.depth).unwrap_or(0.0);
            assert_eq!(actual.depth(x, y).unwrap_or(0.0).to_bits(), expected_depth.to_bits(), "dense oracle depth at ({x}, {y})");
            if let Some(p) = p.filter(|p| p.has_color) {
                let color = &actual.tiles[&tile_key((tx, ty))].col;
                assert_eq!(color[i * 2].to_bits(), p.color[0].to_bits(), "dense oracle color at ({x}, {y})");
                assert_eq!(color[i * 2 + 1].to_bits(), p.color[1].to_bits(), "dense oracle color at ({x}, {y})");
            }
        }
    }

    // Depth still records a later dab even where coverage already reached its ceiling.
    let (x, y) = (-67, 64);
    let mut repeated = CoverageMap::new(0);
    let values = [1.0];
    repeated.accumulate(Rect::new(x, y, x + 1, y + 1), &values, 0.5, None, None);
    repeated.accumulate(Rect::new(x, y, x + 1, y + 1), &values, 0.5, None, Some(&[0.2]));
    repeated.accumulate(Rect::new(x, y, x + 1, y + 1), &values, 0.5, None, Some(&[0.8]));
    assert_eq!(repeated.get(x, y), 0.5);
    assert_eq!(repeated.depth(x, y), Some(0.8));
}

/// Issue #14289: with per-dab colour, a later dab paints over the stroke's earlier dabs also where
/// coverage already reached the opacity ceiling, instead of leaving the first colour on top.
#[test]
fn later_dab_colour_lies_over_earlier_dabs_at_the_ceiling() {
    let px = Rect::new(3, 3, 4, 4);
    let colour = |map: &CoverageMap| {
        let t = &map.tiles[&tile_key((0, 0))];
        let i = pixel_index_for_tile(3, 3);
        [t.col[i * 2] / t.cov[i], t.col[i * 2 + 1] / t.cov[i]]
    };
    for ceil in [1.0, 0.5] {
        let mut map = CoverageMap::new(2);
        map.accumulate(px, &[1.0], ceil, Some(&[1.0, 0.0]), None);
        map.accumulate(px, &[1.0], ceil, Some(&[0.0, 1.0]), None);
        assert_eq!(map.get(3, 3), ceil, "a full dab at the ceiling keeps the coverage");
        let [old, new] = colour(&map);
        assert!(new > 0.99 && old < 0.01, "a full later dab covers the earlier colour (ceiling {ceil}): {old}, {new}");

        // A half-strength dab mixes in, so the earlier colour still shows through.
        map.accumulate(px, &[0.5], ceil, Some(&[1.0, 0.0]), None);
        let [old, new] = colour(&map);
        assert!(old > 0.1 && new > 0.1, "a soft later dab mixes over the earlier colour (ceiling {ceil}): {old}, {new}");
    }

    // Below the ceiling, the same soft dabs mix the same colour at any opacity.
    let soft_mix = |ceil: f32| {
        let mut map = CoverageMap::new(2);
        map.accumulate(px, &[0.5], ceil, Some(&[1.0, 0.0]), None);
        map.accumulate(px, &[0.5], ceil, Some(&[0.0, 1.0]), None);
        colour(&map)[1]
    };
    let (full, half) = (soft_mix(1.0), soft_mix(0.5));
    assert!((full - half).abs() < 1e-5, "the mix below the ceiling does not depend on the opacity: {full} vs {half}");

    // A dab faded below the coverage (Transfer) counts only by its opacity: none at 0 %.
    let faded = |ceil: f32| {
        let mut map = CoverageMap::new(2);
        map.accumulate(px, &[1.0], 1.0, Some(&[1.0, 0.0]), None);
        map.accumulate(px, &[1.0], ceil, Some(&[0.0, 1.0]), None);
        assert_eq!(map.get(3, 3), 1.0, "a fainter dab keeps the coverage");
        colour(&map)
    };
    let [old, new] = faded(0.0);
    assert!(old > 0.99 && new < 0.01, "a 0 % dab leaves the colour: {old}, {new}");
    let [old, new] = faded(0.3);
    assert!(old > 0.1 && new > 0.1 && new < 0.99, "a faint dab mixes in only partly: {old}, {new}");
}

fn pixel_index_for_tile(x: i32, y: i32) -> usize {
    (y.rem_euclid(COV_TILE) * COV_TILE + x.rem_euclid(COV_TILE)) as usize
}

#[test]
fn sparse_large_footprint_only_allocates_and_dirties_nonzero_tiles() {
    let rect = Rect::new(-128, -128, 256, 256);
    let mut vals = vec![0.0; rect.width() as usize * rect.height() as usize];
    vals[pixel_index(rect, -1, 64)] = 0.5;
    let mut map = CoverageMap::new(0);
    map.accumulate(rect, &vals, 0.8, Some(&[1.0]), None);
    assert_eq!(map.tiles.len(), 1);
    assert_eq!(map.take_dirty(), vec![(-1, 1)]);
    assert_eq!(map.get(-1, 64), 0.4);
    assert!(map.tiles.values().all(|tile| tile.col.is_empty() && tile.depth.is_empty()));
    vals.fill(0.0);
    map.accumulate(rect, &vals, 0.8, None, None);
    assert!(map.take_dirty().is_empty());
    assert_eq!(map.tiles.len(), 1);
    let bounds = map.bounds();
    map.accumulate(Rect::new(0, 0, 0, 0), &[], 0.8, None, None);
    assert_eq!(map.bounds(), bounds);
}

/// `texture_at` at a scale other than 100 % is the bilinear value of the four wrapped texels around
/// the sample: x and y are not swapped, and a different fraction on each axis is honoured.
#[test]
fn texture_at_scaled_is_the_bilinear_of_the_wrapped_texels() {
    let (w, h) = (4usize, 3usize);
    let data: Vec<f32> = (0..w * h).map(|i| (i * i) as f32 / 100.0).collect();
    let mut brush = BrushSettings::default();
    brush.texture.scale = 4.0;
    let mut ctx = BrushContext::new(&brush);
    ctx.texture = Some(Arc::new(PatternImage { width: w, height: h, data: data.clone() }));
    let texel = |x: i64, y: i64| data[y.rem_euclid(h as i64) as usize * w + x.rem_euclid(w as i64) as usize];
    for (x, y) in [(5, 2), (2, 5), (-3, 7), (0, 0), (-9, -4)] {
        let (fx, fy) = ((x as f32 + 0.5) / 4.0 - 0.5, (y as f32 + 0.5) / 4.0 - 0.5);
        let (x0, y0) = (fx.floor() as i64, fy.floor() as i64);
        let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
        let top = texel(x0, y0) + (texel(x0 + 1, y0) - texel(x0, y0)) * tx;
        let bottom = texel(x0, y0 + 1) + (texel(x0 + 1, y0 + 1) - texel(x0, y0 + 1)) * tx;
        let want = top + (bottom - top) * ty;
        let got = ctx.texture_at(x, y);
        assert!((got - want).abs() < 1e-5, "({x}, {y}): {got} vs {want}");
    }
}

/// What a GPU stamps (`TipGeometry::value` × flow, the maths its shader repeats) is what
/// `rasterize_into` writes for a plain computed dab: round and elliptical, rotated and flipped,
/// projected, small (sampled by area) and large, soft and hard.
#[test]
fn tip_geometry_gives_the_rasterisers_values() {
    let cases = [
        // size, hardness, roundness, angle (radians), flips, projection (scale, angle)
        (3.0, 0.0, 1.0, 0.0, (false, false), (1.0, 0.0)),
        (5.0, 1.0, 0.6, 0.7, (true, false), (1.0, 0.0)),
        (9.0, 0.5, 1.0, 1.1, (false, false), (1.0, 0.0)),
        (40.0, 0.0, 1.0, 0.0, (false, false), (1.0, 0.0)),
        (40.0, 0.7, 0.4, 0.9, (false, true), (1.0, 0.0)),
        (120.0, 0.3, 0.5, -2.0, (true, true), (0.6, 0.5)),
        (300.0, 0.0, 1.0, 0.0, (false, false), (1.0, 0.0)),
        (300.0, 1.0, 1.0, 0.4, (false, false), (1.0, 0.0)),
        (300.0, 1.0, 0.7, 0.35, (false, false), (1.0, 0.0)),
    ];
    for (size, hardness, roundness, angle, (flip_x, flip_y), (proj_scale, proj_angle)) in cases {
        let brush = BrushSettings { size, hardness, ..BrushSettings::default() };
        let ctx = BrushContext::new(&brush);
        for (cx, cy) in [(60.0, 60.0), (60.37, 60.81), (60.5, 60.5)] {
            let d = Dab { angle, roundness, flip_x, flip_y, proj_scale, proj_angle, ..Dab::round(photocraft_geom::Point { x: cx, y: cy }, size / 2.0, 0.7) };
            let g = ctx.tip_geometry(&d).expect("a plain computed tip");
            let rect = ctx.dab_rect(&d, false);
            assert_eq!(g.rect, rect);
            let mut cpu = Vec::new();
            ctx.rasterize(&d, false, rect, &mut cpu);
            let mut worst = 0.0f32;
            for y in rect.y0..rect.y1 {
                for x in rect.x0..rect.x1 {
                    let v = g.value(x as f32 + 0.5 - g.cx, y as f32 + 0.5 - g.cy) * g.flow;
                    let error = (v - cpu[pixel_index(rect, x, y)]).abs();
                    // `max` would drop a NaN and pass.
                    assert!(error.is_finite(), "size {size} at ({x}, {y}): {v} vs {}", cpu[pixel_index(rect, x, y)]);
                    worst = worst.max(error);
                }
            }
            // The same arithmetic; a rotation or a reordering by the rasteriser's fast paths moves a distance by about 1e-5 px.
            assert!(worst <= 1e-4, "size {size} hardness {hardness} roundness {roundness} angle {angle}: worst {worst}");
        }
    }
}

#[test]
fn stretched_dabs_require_the_cpu_path() {
    let mut brush = BrushSettings::default();
    brush.shape_dynamics.enabled = true;
    brush.shape_dynamics.size.control = crate::brush::Control::PenTilt;
    brush.shape_dynamics.tilt_scale = 1.0;
    assert!(BrushContext::gpu_stampable(&brush).is_err(), "active Tilt Scale can stretch a later dab");

    brush.shape_dynamics.tilt_scale = 0.0;
    let ctx = BrushContext::new(&brush);
    let round = Dab::round(photocraft_geom::Point { x: 20.0, y: 20.0 }, 10.0, 1.0);
    assert!(ctx.tip_geometry(&round).is_some(), "Pen Tilt without Tilt Scale stays stampable");
    assert!(ctx.tip_geometry(&Dab { height: 2.0, ..round }).is_none(), "stretched geometry is refused directly");
}

/// The angle of a projected dab goes into the GPU's maths, so one that isn't finite leaves the
/// dab without geometry; an unprojected dab never reads it.
#[test]
fn a_projected_dab_with_a_non_finite_angle_has_no_geometry() {
    let ctx = BrushContext::new(&BrushSettings::default());
    let dab = |proj_scale| Dab { proj_scale, proj_angle: f32::NAN, ..Dab::round(photocraft_geom::Point { x: 20.0, y: 20.0 }, 10.0, 1.0) };
    assert!(ctx.tip_geometry(&dab(0.6)).is_none());
    assert!(ctx.tip_geometry(&dab(1.0)).is_some());
}

/// Coverage fed from the GPU marks its tile for a preview to redraw, as rasterising it would.
#[test]
fn a_fed_tile_is_dirty() {
    let brush = BrushSettings { size: 20.0, ..BrushSettings::default() };
    let mut renderer = StrokeRenderer::new(&brush, None, 1.0).gpu_coverage();
    renderer.push_dabs(&[StrokePoint::new(100.0, 100.0, 1.0), StrokePoint::new(140.0, 100.0, 1.0)]);
    renderer.finish_dabs();
    let (keys, epoch) = renderer.unfed_keys();
    let key = *keys.first().expect("the dabs touched a tile");
    assert!(renderer.take_dirty_rect().is_empty(), "nothing is rasterised before a feed");
    let coverage = vec![0.5; (COV_TILE * COV_TILE) as usize];
    renderer.feed_coverage((-1, -1), &coverage, epoch);
    assert_eq!(renderer.coverage_at(-63, -63), 0.0, "untouched tiles cannot receive coverage");
    renderer.feed_coverage(key, &coverage, epoch);
    let tile = Rect::new(key.0 * COV_TILE, key.1 * COV_TILE, (key.0 + 1) * COV_TILE, (key.1 + 1) * COV_TILE).intersect(&renderer.bounds());
    assert!(!tile.is_empty());
    assert!(renderer.take_dirty_rect().contains_rect(&tile));
}

/// The dabs a push generates do not depend on rasterising them: a generator on its own makes the
/// stroke renderer's dabs, whatever the chunking.
#[test]
fn a_dab_generator_makes_the_renderers_dabs() {
    let brush = BrushSettings { size: 30.0, hardness: 0.4, spacing: 0.2, ..BrushSettings::default() };
    let pts: Vec<StrokePoint> = (0..40).map(|i| StrokePoint::new(10.0 + i as f64 * 7.3, 50.0 + (i as f64 * 0.4).sin() * 30.0, 1.0)).collect();
    let mut renderer = StrokeRenderer::new(&brush, None, 1.0).record_dabs();
    renderer.push(&pts);
    let mut generator = DabGenerator::new(&brush, 1.0);
    let (mut dabs, mut dual) = (Vec::new(), Vec::new());
    for chunk in pts.chunks(3) {
        generator.push(chunk, &mut dabs, &mut dual);
    }
    assert!(dabs.len() > 40);
    assert_eq!(dabs, renderer.dabs());
}

/// Brushes the GPU cannot stamp say why; a plain one passes.
#[test]
fn only_plain_computed_brushes_are_stampable() {
    assert!(BrushContext::gpu_stampable(&BrushSettings::default()).is_ok());
    let plain = BrushSettings::default();
    for brush in [
        BrushSettings { wet_edges: true, ..plain.clone() },
        BrushSettings { noise: true, ..plain.clone() },
        BrushSettings { erase: true, ..plain.clone() },
        BrushSettings { build_up: true, ..plain.clone() },
        BrushSettings { aliased: true, ..plain.clone() },
        BrushSettings { pressure_opacity: true, ..plain.clone() },
        BrushSettings { mode: BlendMode::Multiply, ..plain.clone() },
        BrushSettings { smoothing: crate::Smoothing { amount: 0.5, ..plain.smoothing.clone() }, ..plain.clone() },
    ] {
        assert!(BrushContext::gpu_stampable(&brush).is_err());
        assert!(BrushContext::new(&brush).tip_geometry(&Dab::round(photocraft_geom::Point { x: 5.0, y: 5.0 }, 4.0, 1.0)).is_none());
    }
}
