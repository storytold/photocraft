//! Dab stamping into a GPU-owned layer mask (the preview-only prototype of #17133): the dabs a
//! stroke makes are drawn into a texture the compositor owns, and that texture is the layer's mask.
//! The CPU's coverage (`StrokeRenderer`) is the reference, so every comparison here feeds both the
//! same dabs.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Adjustment, Color, Document, Fill, Layer, LayerContent, LayerId, LayerMask, Size};
use photocraft_geom::Rect;
use photocraft_gpu::{Compositor, GpuDab, MAX_IN_FLIGHT, MAX_TILES_PER_BUFFER, MaskPrecision, MaskReadback, StampStats, Unsupported};
use photocraft_paint::{BrushContext, BrushSettings, Dab, StrokePoint, StrokeRenderer, TipGeometry};
use photocraft_raster::Surface;

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    comp: Compositor,
}

/// The default adapter with R32F blending where it has it, and a compositor paging at the tile
/// size, so a stroke crosses several cells.
fn gpu() -> Option<Gpu> {
    let adapter = match pollster::block_on(crate::instance().request_adapter(&wgpu::RequestAdapterOptions::default())) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("skipping the stamp tests: no adapter ({e})");
            return None;
        }
    };
    let features = adapter.features() & wgpu::Features::FLOAT32_BLENDABLE;
    let descriptor = wgpu::DeviceDescriptor { required_features: features, ..Default::default() };
    let (device, queue) = match pollster::block_on(adapter.request_device(&descriptor)) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("skipping the stamp tests: no device ({e})");
            return None;
        }
    };
    let mut comp = match Compositor::try_new_with_format(&device, Compositor::preferred_acc_format(&adapter)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("skipping the stamp tests: {e}");
            return None;
        }
    };
    comp.set_texture_limit(256);
    Some(Gpu { device, queue, comp })
}

fn gpu_dab(g: &TipGeometry) -> GpuDab {
    GpuDab {
        rect: g.rect,
        cx: g.cx,
        cy: g.cy,
        ro: g.ro,
        hard_ellipse_radius: g.hard_ellipse_radius,
        core: g.core,
        shoulder: g.shoulder,
        reach2: g.reach2,
        small_reach2: g.small_reach2,
        cs: g.cs,
        sn: g.sn,
        fx: g.fx,
        fy: g.fy,
        proj: g.proj,
        small: g.small,
        flow: g.flow,
        ceil: g.ceil,
    }
}

const W: i32 = 640;
const H: i32 = 480;

/// How long a test waits for the GPU.
const WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Poll for what is left of `deadline`: a loop that waits for read-backs ends with a failed
/// assertion when the device stalls, not after one `WAIT` per poll with the GPU lock held.
fn poll_within(g: &Gpu, readback: &MaskReadback, deadline: std::time::Instant) -> Vec<((i32, i32), Vec<f32>, u64)> {
    readback.poll(&g.device, Some(deadline.saturating_duration_since(std::time::Instant::now())))
}

/// A plain round dab of `radius` at (x, y).
fn dab_at(x: f64, y: f64, radius: f32) -> GpuDab {
    let brush = BrushSettings { size: radius * 2.0, ..BrushSettings::default() };
    let d = Dab::round(photocraft_geom::Point { x, y }, radius, 1.0);
    gpu_dab(&BrushContext::new(&brush).tip_geometry(&d).expect("plain"))
}

/// A dab inside each of the six 256-px cells the canvas takes.
fn every_cell() -> Vec<GpuDab> {
    [(100.0, 100.0), (356.0, 100.0), (612.0, 100.0), (100.0, 356.0), (356.0, 356.0), (612.0, 356.0)].map(|(x, y)| dab_at(x, y, 10.0)).to_vec()
}

/// Ask for `keys` as of `tag` and poll until every request is answered.
fn read_back(g: &Gpu, readback: &MaskReadback, layer: LayerId, keys: &[(i32, i32)], tag: u64) -> Vec<((i32, i32), Vec<f32>, u64)> {
    let mut pending = keys.to_vec();
    let mut tiles = Vec::new();
    let deadline = std::time::Instant::now() + WAIT;
    while std::time::Instant::now() < deadline {
        let taken = readback.request(&g.comp, &g.device, &g.queue, layer, &pending, tag).expect("a layer with an external mask");
        pending.drain(..taken);
        assert!(readback.in_flight() <= MAX_IN_FLIGHT);
        tiles.extend(poll_within(g, readback, deadline));
        if pending.is_empty() && readback.in_flight() == 0 {
            break;
        }
    }
    assert_eq!(tiles.len(), keys.len(), "every tile asked for comes back");
    tiles
}

/// A wavy path across the canvas, with `n` points a little under a brush diameter apart.
fn path(n: usize) -> Vec<StrokePoint> {
    (0..n).map(|i| StrokePoint::new(40.0 + i as f64 * 560.0 / n as f64, 240.0 + (i as f64 * 0.31).sin() * 150.0, 1.0)).collect()
}

/// The stroke's dabs and its CPU coverage over the canvas.
fn cpu_stroke(brush: &BrushSettings, pts: &[StrokePoint]) -> (Vec<Dab>, Vec<f32>) {
    let mut renderer = StrokeRenderer::new(brush, None, 1.0).record_dabs();
    renderer.push(pts);
    renderer.finish();
    (renderer.dabs().to_vec(), renderer.coverage_in(Rect::new(0, 0, W, H)))
}

/// A document with a stroke colour layer above the background, its mask empty.
fn document(opacity: f32) -> (Document, LayerId) {
    let mut doc = Document::with_background("stamp", Size::new(W as u32, H as u32), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut layer = Layer::new("Stroke", LayerContent::Fill(Fill::Solid(Color::rgba(0.9, 0.2, 0.1, 1.0))));
    layer.mask = Some(LayerMask { surface: Surface::with_default(PixelFormat::GRAY8, &[0.0]), enabled: true, linked: true, density: 1.0, feather: 0.0 });
    layer.opacity = opacity;
    let id = layer.id;
    doc.insert_above(None, layer);
    (doc, id)
}

/// Stamp `dabs` a few at a time, each call submitted on its own as a live stroke's frames are.
fn stamp(g: &mut Gpu, layer: LayerId, dabs: &[GpuDab]) -> usize {
    let mut created = 0;
    for chunk in dabs.chunks(7) {
        let mut encoder = g.device.create_command_encoder(&Default::default());
        let stats = g.comp.stamp_dabs(&g.device, &g.queue, &mut encoder, layer, chunk).expect("stamping");
        g.queue.submit([encoder.finish()]);
        created += stats.cells_created;
    }
    created
}

/// Stamp `dabs` in one call, whatever comes of it.
fn try_stamp(g: &mut Gpu, layer: LayerId, dabs: &[GpuDab]) -> Result<StampStats, Unsupported> {
    let mut encoder = g.device.create_command_encoder(&Default::default());
    let stats = g.comp.stamp_dabs(&g.device, &g.queue, &mut encoder, layer, dabs);
    g.queue.submit([encoder.finish()]);
    stats
}

/// A mask texture's values (R32F or R16F), row-major over `rect`.
fn read(g: &Gpu, texture: &wgpu::Texture, rect: Rect) -> Vec<f32> {
    let (w, h) = (rect.width(), rect.height());
    let half = texture.format() == wgpu::TextureFormat::R16Float;
    let row = (w * if half { 2 } else { 4 }).next_multiple_of(256);
    let buffer = g.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("stamp readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = g.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    g.queue.submit([encoder.finish()]);
    let (send, receive) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = send.send(r);
    });
    g.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(WAIT) }).unwrap();
    receive.recv_timeout(std::time::Duration::from_secs(1)).unwrap().unwrap();
    let data = buffer.slice(..).get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            out.push(if half {
                let at = y * row as usize + x * 2;
                photocraft_gpu::f16_to_f32(u16::from_le_bytes([data[at], data[at + 1]]))
            } else {
                let at = y * row as usize + x * 4;
                f32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
            });
        }
    }
    out
}

/// The external mask over the canvas (0 where no cell exists).
fn mask_of(g: &Gpu, layer: LayerId) -> Vec<f32> {
    let mut out = vec![0.0f32; (W * H) as usize];
    for (rect, texture) in g.comp.external_mask_cells(layer) {
        let values = read(g, texture, rect);
        for (i, v) in values.into_iter().enumerate() {
            let (x, y) = (rect.x0 + (i as u32 % rect.width()) as i32, rect.y0 + (i as u32 / rect.width()) as i32);
            // A cell reaches to the tile grid, and to wherever dabs went, past the canvas.
            if (0..W).contains(&x) && (0..H).contains(&y) {
                out[(y * W + x) as usize] = v;
            }
        }
    }
    out
}

/// The worst difference between the stamped mask and the CPU's coverage of the same dabs, and the
/// precision it was stored in.
fn worst_difference(g: &mut Gpu, brush: &BrushSettings, pts: &[StrokePoint], precision: Option<MaskPrecision>) -> (f32, MaskPrecision) {
    let (doc, layer) = document(1.0);
    let used = g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), precision);
    let (dabs, cpu) = cpu_stroke(brush, pts);
    let ctx = BrushContext::new(brush);
    let gpu_dabs: Vec<GpuDab> = dabs.iter().filter_map(|d| ctx.tip_geometry(d)).map(|t| gpu_dab(&t)).collect();
    assert_eq!(gpu_dabs.len(), dabs.len(), "every dab of a plain brush is stampable");
    stamp(g, layer, &gpu_dabs);
    let mask = mask_of(g, layer);
    g.comp.clear_external_mask(layer);
    let errors = mask.iter().zip(&cpu).map(|(a, b)| {
        // `max` would drop a NaN and pass.
        assert!(a.is_finite() && b.is_finite(), "stamped {a} against {b}");
        (a - b).abs()
    });
    (errors.fold(0.0, f32::max), used)
}

fn precisions(g: &Gpu) -> Vec<MaskPrecision> {
    let mut all = vec![MaskPrecision::Half];
    if Compositor::full_precision_masks(&g.device) {
        all.push(MaskPrecision::Full);
    }
    all
}

/// Plain round tips, 3 to 300 px, soft to hard, round and squashed and turned, low flow and high,
/// many overlapping dabs: the stamped mask is the CPU's coverage within the precision's rounding.
#[test]
fn stamped_coverage_matches_the_cpu() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    // size, hardness, roundness, angle (degrees), flow, spacing, points
    let cases = [
        (3.0, 0.0, 1.0, 0.0, 1.0, 0.25, 160),
        (3.0, 1.0, 1.0, 0.0, 0.5, 0.25, 160),
        (8.0, 0.5, 0.5, 30.0, 1.0, 0.1, 160),
        (20.0, 0.0, 1.0, 0.0, 0.2, 0.1, 120),
        (40.0, 0.5, 0.6, 40.0, 1.0, 0.1, 80),
        (40.0, 1.0, 1.0, 0.0, 0.3, 0.05, 80),
        (100.0, 0.0, 1.0, 0.0, 1.0, 0.1, 40),
        (100.0, 0.5, 0.4, 75.0, 0.6, 0.1, 40),
        (300.0, 0.0, 1.0, 0.0, 1.0, 0.1, 24),
        (300.0, 1.0, 0.7, 20.0, 0.1, 0.05, 24),
    ];
    for (size, hardness, roundness, angle, flow, spacing, n) in cases {
        let brush = BrushSettings { size, hardness, roundness, angle, flow, spacing, ..BrushSettings::default() };
        for precision in precisions(&g) {
            let (worst, used) = worst_difference(&mut g, &brush, &path(n), Some(precision));
            assert_eq!(used, precision);
            // R32F: only the shader's float arithmetic against the rasteriser's (a few 1e-6 on an
            // RTX 4060, 6e-8 on lavapipe, tip profile and a hundred overlapping blends included).
            // R16F: each blend rounds to a half (an 11-bit significand, a step of 2^-11 near 1),
            // so the error is the sum of those roundings over the dabs that overlap a pixel,
            // about 1 / spacing of them. A GPU rounding to nearest stays under 2.2e-3 (4 dabs per
            // pixel and more); lavapipe measured 6.6e-3 at 10 (a step and a third per dab, as if
            // it rounded down). The limit allows two steps per overlapping dab.
            let limit = match precision {
                MaskPrecision::Full => 2e-4,
                MaskPrecision::Half => 2.0 * (1.0 / 2048.0) / spacing,
            };
            eprintln!("stamp size {size} hardness {hardness} roundness {roundness} flow {flow} {precision:?}: worst difference {worst:.2e}");
            assert!(
                worst <= limit,
                "size {size} hardness {hardness} roundness {roundness} angle {angle} flow {flow} {precision:?}: worst difference {worst:.2e}"
            );
        }
    }
}

/// The live document with the external mask, rendered on the GPU, is the document whose mask holds
/// the same stroke's strength (`min(coverage × opacity, 1)`, what the CPU's live overlay writes).
#[test]
fn the_live_document_with_an_external_mask_matches_the_cpu_overlay() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let opacity = 0.6;
    let brush = BrushSettings { size: 60.0, hardness: 0.3, flow: 0.5, spacing: 0.1, opacity, ..BrushSettings::default() };
    let (dabs, cpu) = cpu_stroke(&brush, &path(60));
    let (live, layer) = document(opacity);
    g.comp.begin_external_mask(&g.device, live.id, layer, live.bounds(), None);
    let ctx = BrushContext::new(&brush);
    let gpu_dabs: Vec<GpuDab> = dabs.iter().filter_map(|d| ctx.tip_geometry(d)).map(|t| gpu_dab(&t)).collect();
    stamp(&mut g, layer, &gpu_dabs);
    let shown = photocraft_gpu::render_to_vec(&mut g.comp, &g.device, &g.queue, &live, live.bounds()).expect("the live document renders");

    // The CPU overlay: the layer at full opacity through a mask holding the stroke's strength.
    let (mut overlay, id) = document(1.0);
    let strength: Vec<f32> = cpu.iter().map(|c| (c * opacity).min(1.0)).collect();
    let mask = overlay.layer_mut(id).and_then(|l| l.mask.as_mut()).expect("the colour layer has a mask");
    mask.surface.write_region(Rect::new(0, 0, W, H), &strength);
    let expected = photocraft_compose::flatten(&overlay);

    let error = |a: &[f32; 4], b: &[f32; 4], k: usize| {
        let (x, y) = if k == 3 { (a[3], b[3]) } else { (a[k] * a[3], b[k] * b[3]) };
        // `max` would drop a NaN and pass.
        assert!(x.is_finite() && y.is_finite(), "shown {a:?} against {b:?}");
        (x - y).abs()
    };
    let worst = shown.iter().zip(&expected.px).map(|(a, b)| (0..4).map(|k| error(a, b, k)).fold(0.0f32, f32::max)).fold(0.0f32, f32::max);
    assert!(worst <= 3.0 / 255.0, "the live document differs from the overlay by {:.2}/255", worst * 255.0);
    // The stroke is on screen, not the empty document mask.
    assert!(shown.iter().any(|p| p[1] < 0.7), "the stroke did not show");
    g.comp.clear_external_mask(layer);
}

/// A render never writes an external mask: its pages are not uploaded to, cleared or evicted, the
/// document's mask surface (empty, or holding something else) says nothing about them, and a
/// layer whose document mask is empty still shows the stamped pixels.
#[test]
fn a_render_leaves_the_external_mask_alone() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let brush = BrushSettings { size: 50.0, hardness: 0.0, ..BrushSettings::default() };
    let (empty, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, empty.id, layer, empty.bounds(), None);
    let (dabs, _) = cpu_stroke(&brush, &path(30));
    let ctx = BrushContext::new(&brush);
    let gpu_dabs: Vec<GpuDab> = dabs.iter().filter_map(|d| ctx.tip_geometry(d)).map(|t| gpu_dab(&t)).collect();
    stamp(&mut g, layer, &gpu_dabs);
    let before = mask_of(&g, layer);
    assert!(before.iter().any(|v| *v > 0.5), "the stroke stamped something");

    // An empty mask surface: the stroke shows through the external texture.
    let first = photocraft_gpu::render_to_vec(&mut g.comp, &g.device, &g.queue, &empty, empty.bounds()).expect("renders");
    let (_, again) = photocraft_gpu::render_to_vec_stats(&mut g.comp, &g.device, &g.queue, &empty, empty.bounds()).expect("renders again");
    assert_eq!(again.tiles_uploaded, 0, "a second render of an unchanged document uploads nothing");
    assert_eq!(mask_of(&g, layer), before);
    let at = |out: &[[f32; 4]], x: i32, y: i32| out[(y * W + x) as usize];
    let inked = before.iter().position(|v| *v > 0.99).expect("a fully covered pixel");
    let (ix, iy) = (inked as i32 % W, inked as i32 / W);
    assert!(at(&first, ix, iy)[1] < 0.5, "the covered pixel shows the stroke colour");
    assert!(at(&first, W - 1, H - 1)[1] > 0.99, "an uncovered pixel stays background");

    // A mask surface that holds something else, away from the stroke, changes nothing.
    let mut changed = empty.clone();
    changed.layer_mut(layer).and_then(|l| l.mask.as_mut()).expect("a mask").surface.fill_rect(Rect::new(W - 100, H - 100, W, H), &[1.0]);
    let second = photocraft_gpu::render_to_vec(&mut g.comp, &g.device, &g.queue, &changed, changed.bounds()).expect("renders");
    assert_eq!(mask_of(&g, layer), before);
    assert!(at(&second, W - 1, H - 1)[1] > 0.99, "the document mask's own pixels are not the external mask's");
    assert_eq!(at(&second, ix, iy), at(&first, ix, iy));
}

/// Cells exist only where dabs reach, on the canvas or past it: a stroke inside one cell makes
/// one texture, one across several makes each it touches; clearing the mask frees them, and the precision follows the
/// device.
#[test]
fn cells_are_made_as_dabs_reach_them() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    let used = g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    assert_eq!(used == MaskPrecision::Full, Compositor::full_precision_masks(&g.device));
    assert_eq!(g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), Some(MaskPrecision::Half)), MaskPrecision::Half);
    assert!(g.comp.has_external_mask(layer));
    // 256-px cells: the first dab is inside cell (0, 0).
    assert_eq!(stamp(&mut g, layer, &[dab_at(100.0, 100.0, 10.0)]), 1);
    assert_eq!(g.comp.external_mask_cells(layer).len(), 1);
    // One on the corner of four cells reaches all of those on the canvas.
    assert_eq!(stamp(&mut g, layer, &[dab_at(256.0, 256.0, 10.0)]), 3);
    assert_eq!(g.comp.external_mask_cells(layer).len(), 4);
    // Past the canvas too: each of these is well inside one cell, and makes it.
    let outside = [dab_at(-384.0, -384.0, 10.0), dab_at(5000.0, 40.0, 10.0)];
    assert_eq!(stamp(&mut g, layer, &outside), 2);
    {
        let cells = g.comp.external_mask_cells(layer);
        assert_eq!(cells.len(), 6);
        for dab in outside {
            assert!(cells.iter().any(|(r, _)| r.contains_rect(&dab.rect)), "no cell holds {:?}", dab.rect);
        }
    }
    g.comp.clear_external_mask(layer);
    assert!(g.comp.external_mask_cells(layer).is_empty());
    assert!(!g.comp.has_external_mask(layer));
}

/// Requested coverage tiles come back with the values stamped, from tiles in several page cells,
/// in both precisions (R16F converted to `f32`); a tile no texture holds reads as zeros; and the
/// queue holds a bounded number of buffers.
#[test]
fn requested_tiles_come_back_with_the_stamped_values() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let brush = BrushSettings { size: 70.0, hardness: 0.0, spacing: 0.1, ..BrushSettings::default() };
    let (dabs, _) = cpu_stroke(&brush, &path(50));
    let ctx = BrushContext::new(&brush);
    let gpu_dabs: Vec<GpuDab> = dabs.iter().filter_map(|d| ctx.tip_geometry(d)).map(|t| gpu_dab(&t)).collect();
    for precision in precisions(&g) {
        let (doc, layer) = document(1.0);
        g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), Some(precision));
        stamp(&mut g, layer, &gpu_dabs);
        let mask = mask_of(&g, layer);
        let mut keys: Vec<(i32, i32)> = (0..(W + 63) / 64).flat_map(|x| (0..(H + 63) / 64).map(move |y| (x, y))).collect();
        keys.push((500, 500));
        let readback = MaskReadback::new();
        let tiles = read_back(&g, &readback, layer, &keys, 7);
        assert!(readback.bytes_requested() > 0);
        let mut seen = 0;
        for ((tx, ty), values, tag) in tiles {
            assert_eq!(tag, 7, "the tag of the request comes back");
            assert_eq!(values.len(), 64 * 64);
            if tx == 500 {
                assert!(values.iter().all(|v| *v == 0.0), "no texture, no coverage");
                continue;
            }
            for (i, v) in values.iter().enumerate() {
                let (x, y) = (tx * 64 + (i % 64) as i32, ty * 64 + (i / 64) as i32);
                if x < W && y < H {
                    assert_eq!(*v, mask[(y * W + x) as usize], "{precision:?} tile ({tx}, {ty}) pixel ({x}, {y})");
                    seen += 1;
                }
            }
        }
        assert_eq!(seen, (W * H) as usize, "every pixel of the canvas came back");
        g.comp.clear_external_mask(layer);
    }
}

/// `request_all` asks for every key whatever is in flight: more staging buffers than the capped
/// request allows are out at once, and every tile still comes back with the request's tag.
#[test]
fn request_all_goes_past_the_in_flight_cap() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let brush = BrushSettings { size: 70.0, hardness: 0.0, spacing: 0.1, ..BrushSettings::default() };
    let (dabs, _) = cpu_stroke(&brush, &path(20));
    let ctx = BrushContext::new(&brush);
    let gpu_dabs: Vec<GpuDab> = dabs.iter().filter_map(|d| ctx.tip_geometry(d)).map(|t| gpu_dab(&t)).collect();
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    stamp(&mut g, layer, &gpu_dabs);
    let tiles: Vec<(i32, i32)> = (0..(W + 63) / 64).flat_map(|x| (0..(H + 63) / 64).map(move |y| (x, y))).collect();
    // More keys than the capped request would take at once: each of MAX_IN_FLIGHT + 2 buffers full.
    let keys: Vec<(i32, i32)> = tiles.iter().copied().cycle().take(photocraft_gpu::MAX_TILES_PER_BUFFER * (photocraft_gpu::MAX_IN_FLIGHT + 2)).collect();
    let readback = MaskReadback::new();
    readback.request_all(&g.comp, &g.device, &g.queue, layer, &keys, 9).expect("a layer with an external mask");
    assert!(readback.in_flight() > photocraft_gpu::MAX_IN_FLIGHT, "every buffer is out at once: {}", readback.in_flight());
    let mut back = Vec::new();
    let deadline = std::time::Instant::now() + WAIT;
    while std::time::Instant::now() < deadline {
        back.extend(poll_within(&g, &readback, deadline));
        if readback.in_flight() == 0 {
            break;
        }
    }
    assert_eq!(back.len(), keys.len(), "every tile came back");
    assert!(back.iter().all(|(_, values, tag)| *tag == 9 && values.len() == 64 * 64));
    assert_eq!(readback.in_flight(), 0);
    g.comp.clear_external_mask(layer);
    assert!(readback.request_all(&g.comp, &g.device, &g.queue, layer, &[], 10).is_err());
    assert_eq!(readback.in_flight(), 0);
}

/// A smoothing tail stamped over the settled coverage (`stamp_tail`) is taken back exactly
/// (`restore_tail`, or the next `stamp_tail`): the mask is then the settled stamps alone, bit for
/// bit, in both precisions, across page cells, and over cells the settled stamps never made.
#[test]
fn a_stamped_tail_is_taken_back_exactly() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let brush = BrushSettings { size: 40.0, hardness: 0.3, flow: 0.6, spacing: 0.1, ..BrushSettings::default() };
    let ctx = BrushContext::new(&brush);
    let dab_at = |x: f64, y: f64| {
        let d = Dab::round(photocraft_geom::Point { x, y }, 20.0, 0.6);
        gpu_dab(&ctx.tip_geometry(&d).expect("plain"))
    };
    let tail = |g: &mut Gpu, layer: LayerId, dabs: &[GpuDab]| {
        let mut encoder = g.device.create_command_encoder(&Default::default());
        let saved = g.comp.stamp_tail(&g.device, &g.queue, &mut encoder, layer, dabs).expect("stamping a tail");
        g.queue.submit([encoder.finish()]);
        saved
    };
    for precision in precisions(&g) {
        let (doc, layer) = document(1.0);
        g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), Some(precision));
        let (dabs, _) = cpu_stroke(&brush, &path(30));
        let settled: Vec<GpuDab> = dabs.iter().filter_map(|d| ctx.tip_geometry(d)).map(|t| gpu_dab(&t)).collect();
        stamp(&mut g, layer, &settled);
        let before = mask_of(&g, layer);
        assert!(before.iter().any(|v| *v > 0.0), "the settled stroke is there");

        // Over the corner of four 256 px cells, then moved: each changes the mask, and the second
        // replaces the first.
        let first = tail(&mut g, layer, &[dab_at(240.0, 240.0), dab_at(256.0, 256.0), dab_at(280.0, 270.0)]);
        let with_first = mask_of(&g, layer);
        assert!(first >= 4, "the tail's tiles were saved ({first})");
        assert!(with_first != before, "{precision:?}: the tail is in the mask");
        let second = tail(&mut g, layer, &[dab_at(300.0, 200.0), dab_at(250.0, 300.0)]);
        let with_second = mask_of(&g, layer);
        assert!(second > 0 && with_second != before && with_second != with_first, "{precision:?}: the moved tail replaces the first");
        // A tail over cells the settled stamps never reached (the corner of the canvas), then the
        // first one's place again: nothing of the earlier tails stays.
        tail(&mut g, layer, &[dab_at(620.0, 460.0)]);
        tail(&mut g, layer, &[dab_at(240.0, 240.0), dab_at(256.0, 256.0), dab_at(280.0, 270.0)]);
        assert!(mask_of(&g, layer) == with_first, "{precision:?}: the same tail gives the same mask whatever came before");

        let mut encoder = g.device.create_command_encoder(&Default::default());
        g.comp.restore_tail(&mut encoder, layer);
        g.queue.submit([encoder.finish()]);
        assert!(mask_of(&g, layer) == before, "{precision:?}: the mask is the settled stamps alone after the tail is taken back");
        // Nothing left to take back: a second restore, and a tail with no dabs, change nothing.
        let mut encoder = g.device.create_command_encoder(&Default::default());
        g.comp.restore_tail(&mut encoder, layer);
        g.queue.submit([encoder.finish()]);
        assert_eq!(tail(&mut g, layer, &[]), 0);
        assert!(mask_of(&g, layer) == before, "{precision:?}: restoring twice changes nothing");

        // Stamps after a restore land on the settled coverage as if there had been no tail.
        tail(&mut g, layer, &[dab_at(250.0, 250.0)]);
        let mut encoder = g.device.create_command_encoder(&Default::default());
        g.comp.restore_tail(&mut encoder, layer);
        g.queue.submit([encoder.finish()]);
        stamp(&mut g, layer, &[dab_at(260.0, 262.0)]);
        let after = mask_of(&g, layer);
        let (plain, plain_layer) = document(1.0);
        g.comp.begin_external_mask(&g.device, plain.id, plain_layer, plain.bounds(), Some(precision));
        stamp(&mut g, plain_layer, &settled);
        stamp(&mut g, plain_layer, &[dab_at(260.0, 262.0)]);
        assert!(after == mask_of(&g, plain_layer), "{precision:?}: a stamp after a restored tail is a stamp without one");
        g.comp.clear_external_mask(layer);
        g.comp.clear_external_mask(plain_layer);
    }
}

/// A tail reaches past the canvas as the stroke's dabs do: it is stamped there and taken back.
#[test]
fn a_tail_past_the_canvas_is_stamped_and_taken_back() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    let mut encoder = g.device.create_command_encoder(&Default::default());
    g.comp.stamp_tail(&g.device, &g.queue, &mut encoder, layer, &[dab_at(-40.0, 40.0, 10.0)]).expect("stamping a tail");
    g.queue.submit([encoder.finish()]);
    let readback = MaskReadback::new();
    let shown = read_back(&g, &readback, layer, &[(-1, 0)], 1);
    assert!(shown[0].1.iter().any(|v| *v > 0.0), "the tail left of the canvas is stamped");
    let mut encoder = g.device.create_command_encoder(&Default::default());
    g.comp.restore_tail(&mut encoder, layer);
    g.queue.submit([encoder.finish()]);
    let restored = read_back(&g, &readback, layer, &[(-1, 0)], 2);
    assert!(restored[0].1.iter().all(|v| *v == 0.0), "and taken back");
}

/// A tile no texture holds takes its place in the queue: the tiles come back in the order they
/// were asked for.
#[test]
fn zero_tiles_come_back_in_request_order() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    stamp(&mut g, layer, &[dab_at(100.0, 100.0, 10.0)]);
    let readback = MaskReadback::new();
    for (key, tag) in [((1, 1), 1), ((500, 500), 2)] {
        assert_eq!(readback.request(&g.comp, &g.device, &g.queue, layer, &[key], tag), Ok(1));
    }
    let mut tags = Vec::new();
    let deadline = std::time::Instant::now() + WAIT;
    while std::time::Instant::now() < deadline {
        tags.extend(poll_within(&g, &readback, deadline).into_iter().map(|(_, _, tag)| tag));
        if readback.in_flight() == 0 {
            break;
        }
    }
    assert_eq!(tags, [1, 2]);
}

#[test]
fn zero_only_requests_count_against_the_in_flight_cap() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    let readback = MaskReadback::new();
    for i in 0..MAX_IN_FLIGHT {
        assert_eq!(readback.request(&g.comp, &g.device, &g.queue, layer, &[(500, 500)], i as u64), Ok(1));
    }
    assert_eq!(readback.request(&g.comp, &g.device, &g.queue, layer, &[(500, 500)], 99), Ok(0), "the queue is full until a poll");
}

/// Requests of every size, one after another, leave a bounded amount of staging memory behind.
#[test]
fn the_readback_pool_keeps_a_bounded_number_of_bytes() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    stamp(&mut g, layer, &every_cell());
    let keys: Vec<(i32, i32)> = (0..(W + 63) / 64).flat_map(|x| (0..(H + 63) / 64).map(move |y| (x, y))).collect();
    let readback = MaskReadback::new();
    for n in 16..=MAX_TILES_PER_BUFFER {
        let wanted: Vec<(i32, i32)> = keys.iter().copied().cycle().take(n).collect();
        read_back(&g, &readback, layer, &wanted, 1);
        let bound = (MAX_IN_FLIGHT * MAX_TILES_PER_BUFFER) as u64 * 64 * 256;
        assert!(readback.staging_bytes() <= bound, "after {n} tiles: {} bytes held", readback.staging_bytes());
    }
}

/// A lost mask is an error, not tiles of zeros; and a layer's ordinary mask is not an external
/// one.
#[test]
fn a_read_back_of_a_layer_without_an_external_mask_is_refused() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (mut doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    stamp(&mut g, layer, &[dab_at(100.0, 100.0, 10.0)]);
    g.comp.clear_external_mask(layer);
    let readback = MaskReadback::new();
    assert!(readback.request(&g.comp, &g.device, &g.queue, layer, &[(1, 1)], 1).is_err());
    doc.layer_mut(layer).and_then(|l| l.mask.as_mut()).expect("a mask").surface.fill_rect(Rect::new(0, 0, W, H), &[1.0]);
    photocraft_gpu::render_to_vec(&mut g.comp, &g.device, &g.queue, &doc, doc.bounds()).expect("renders");
    assert!(g.comp.external_mask_cells(layer).is_empty());
}

/// A dab past what a cell covers grows the cell: what was stamped stays, and the new dab lands
/// beyond the canvas's tiles.
#[test]
fn a_dab_past_the_canvas_grows_its_cell_and_keeps_what_was_stamped() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    // Pages larger than the canvas, so its one cell starts smaller than a page.
    g.comp.set_texture_limit(2048);
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    assert_eq!(stamp(&mut g, layer, &[dab_at(100.0, 100.0, 10.0)]), 1);
    let readback = MaskReadback::new();
    let before = read_back(&g, &readback, layer, &[(1, 1)], 1);
    assert!(before[0].1.iter().any(|v| *v > 0.0));
    assert_eq!(stamp(&mut g, layer, &[dab_at(700.0, 500.0, 40.0)]), 0, "the cell grows, none is made");
    {
        let cells = g.comp.external_mask_cells(layer);
        assert_eq!(cells.len(), 1);
        assert!(cells[0].0.y1 >= 540, "{:?}", cells[0].0);
    }
    let after = read_back(&g, &readback, layer, &[(1, 1), (10, 8)], 2);
    assert_eq!(after[0].1, before[0].1, "the earlier dab is kept");
    assert!(after[1].1.iter().any(|v| *v > 0.0), "the dab past the canvas's tiles is stamped");
}

#[test]
fn an_external_mask_past_the_budget_is_refused_whole() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    assert_eq!(stamp(&mut g, layer, &[dab_at(100.0, 100.0, 10.0)]), 1);
    let before = mask_of(&g, layer);
    // Room for two R32F cells; the stroke wants all six, in either precision more than that.
    let budget = 2 * 256 * 256 * 4;
    g.comp.set_resident_budget(budget);
    let refused = try_stamp(&mut g, layer, &every_cell());
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(g.comp.external_mask_cells(layer).len(), 1);
    assert_eq!(mask_of(&g, layer), before);
    assert!(g.comp.resident_bytes() <= budget);
}

#[test]
fn a_failed_mask_cell_allocation_is_refused_and_leaves_no_cell() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    g.comp.fail_layer_allocs(1);
    let dab = [dab_at(100.0, 100.0, 10.0)];
    let refused = try_stamp(&mut g, layer, &dab);
    assert!(refused.is_err(), "{refused:?}");
    assert!(g.comp.external_mask_cells(layer).is_empty());
    assert!(try_stamp(&mut g, layer, &dab).is_ok());
    assert_eq!(g.comp.external_mask_cells(layer).len(), 1);
}

#[test]
fn reset_cache_keeps_a_strokes_external_mask() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    stamp(&mut g, layer, &every_cell());
    let before = mask_of(&g, layer);
    assert!(before.iter().any(|v| *v > 0.5));
    g.comp.reset_cache();
    assert_eq!(mask_of(&g, layer), before);
}

/// A document closed before its stroke stamped anything has no page to be found by.
#[test]
fn closing_a_document_drops_its_external_masks() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    g.comp.retain_docs(|d| d != doc.id);
    assert!(!g.comp.has_external_mask(layer));
}

/// A stroke changes its mask without changing the document, so no cached composite may hold its
/// layer; the layers below it are still composited once and reused.
#[test]
fn a_live_external_mask_keeps_the_composite_below_it_cached() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (mut doc, layer) = document(1.0);
    let invert = || Layer::new("invert", LayerContent::Adjustment(Adjustment::Invert));
    // Two adjustments under the stroke's layer and two over it.
    for _ in 0..2 {
        doc.layers.insert(1, invert());
        doc.layers.push(invert());
    }
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    stamp(&mut g, layer, &every_cell());
    let render = |g: &mut Gpu| photocraft_gpu::render_to_vec_stats(&mut g.comp, &g.device, &g.queue, &doc, doc.bounds()).expect("renders");
    let (first, _) = render(&mut g);
    render(&mut g);
    let (third, stats) = render(&mut g);
    assert!(stats.prefix_hits > 0, "{stats:?}");
    assert_eq!(third, first);
    // A new stamp in an area nothing was stamped in shows at once, though the prefix is reused:
    // the render matches one drawn with an empty cache.
    stamp(&mut g, layer, &[dab_at(200.0, 200.0, 12.0)]);
    let (updated, stats) = render(&mut g);
    assert!(stats.prefix_hits > 0, "{stats:?}");
    assert_ne!(updated, first, "the new stamp is visible");
    g.comp.reset_cache();
    let (rebuilt, _) = render(&mut g);
    assert_eq!(updated, rebuilt, "the reused prefix did not hide or double the new stamp");
}

/// The pages a finished render left behind are not in use: stamping into a full budget drops them
/// to make room, and only a render's own cell keeps its pages.
#[test]
fn stamping_reclaims_the_pages_of_a_finished_render() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    let precision = g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    // In the canvas's corner cell, so that growing it past the edge adds a little.
    stamp(&mut g, layer, &[dab_at(630.0, 470.0, 5.0)]);
    photocraft_gpu::render_to_vec(&mut g.comp, &g.device, &g.queue, &doc, doc.bounds()).expect("renders");
    let bytes_per_pixel = if precision == MaskPrecision::Full { 4 } else { 2 };
    let mask: u64 = g.comp.external_mask_cells(layer).iter().map(|(r, _)| u64::from(r.width()) * u64::from(r.height()) * bytes_per_pixel).sum();
    assert!(g.comp.resident_bytes() > mask, "the render left an ordinary page behind");
    // No room beyond what is resident: a dab past the canvas grows the cell only if that page goes.
    let budget = g.comp.resident_bytes();
    g.comp.set_resident_budget(budget);
    let grown = try_stamp(&mut g, layer, &[dab_at(f64::from(W) + 5.0, 470.0, 5.0)]);
    assert!(grown.is_ok(), "{grown:?}");
    assert!(g.comp.resident_bytes() <= budget);
}

/// Tile keys at the ends of the coordinate range have no cell: they read as zeros, with no
/// overflow in working out where they would be.
#[test]
fn a_tile_at_the_edge_of_the_coordinate_range_reads_as_absent() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    stamp(&mut g, layer, &[dab_at(100.0, 100.0, 10.0)]);
    let readback = MaskReadback::new();
    let tiles = read_back(&g, &readback, layer, &[(i32::MAX, i32::MAX), (i32::MIN, 0)], 1);
    assert_eq!(tiles.len(), 2);
    assert!(tiles.iter().all(|(_, values, _)| values.iter().all(|v| *v == 0.0)));
}

/// A tail, recorded and submitted, whatever comes of it.
fn try_tail(g: &mut Gpu, layer: LayerId, dabs: &[GpuDab]) -> Result<usize, Unsupported> {
    let mut encoder = g.device.create_command_encoder(&Default::default());
    let saved = g.comp.stamp_tail(&g.device, &g.queue, &mut encoder, layer, dabs);
    g.queue.submit([encoder.finish()]);
    saved
}

/// A tail that cannot be made leaves the one before it in the mask, and still restorable: what
/// the refused call recorded is dropped, as the canvas does on an error.
#[test]
fn a_refused_tail_leaves_the_previous_tail_restorable() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    stamp(&mut g, layer, &[dab_at(100.0, 100.0, 10.0)]);
    let before = mask_of(&g, layer);
    try_tail(&mut g, layer, &[dab_at(100.0, 100.0, 20.0)]).expect("a tail");
    let with_tail = mask_of(&g, layer);
    assert!(with_tail != before, "the tail is in the mask");
    // The next tail needs a cell nothing has made: its allocation fails.
    g.comp.fail_layer_allocs(1);
    let mut dropped = g.device.create_command_encoder(&Default::default());
    let refused = g.comp.stamp_tail(&g.device, &g.queue, &mut dropped, layer, &[dab_at(356.0, 100.0, 20.0)]);
    assert!(refused.is_err(), "{refused:?}");
    drop(dropped);
    assert!(mask_of(&g, layer) == with_tail, "a refused tail changes nothing");
    let mut encoder = g.device.create_command_encoder(&Default::default());
    g.comp.restore_tail(&mut encoder, layer);
    g.queue.submit([encoder.finish()]);
    assert!(mask_of(&g, layer) == before, "the previous tail is still taken back");
}

/// A tail's backup makes room the way a new cell does: the ordinary pages a finished render left
/// behind go before the tail is refused for want of memory.
#[test]
fn a_tail_backup_reclaims_the_pages_of_a_finished_render() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    stamp(&mut g, layer, &[dab_at(100.0, 100.0, 10.0)]);
    photocraft_gpu::render_to_vec(&mut g.comp, &g.device, &g.queue, &doc, doc.bounds()).expect("renders");
    // The pages that are resident now are all there is room for: a tail inside the mask's cell adds
    // no cell, only a backup, which fits once the render's page goes.
    let full = g.comp.resident_bytes();
    g.comp.set_resident_budget(full);
    let tail = try_tail(&mut g, layer, &[dab_at(100.0, 100.0, 20.0)]);
    assert!(tail.is_ok(), "{tail:?}");
    assert!(g.comp.resident_bytes() < full, "an ordinary page went to make room");
}

/// The backup of a tail is memory like the mask's cells: it counts against the resident budget,
/// and a tail that fits the backup the layer already holds does not pay for it again.
#[test]
fn a_tail_backup_counts_against_the_resident_budget() {
    let _lock = crate::GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut g) = gpu() else { return };
    let (doc, layer) = document(1.0);
    g.comp.begin_external_mask(&g.device, doc.id, layer, doc.bounds(), None);
    stamp(&mut g, layer, &[dab_at(100.0, 100.0, 10.0)]);
    let before = mask_of(&g, layer);
    // Room for the cell alone: a tail inside it adds no cell, but its backup does not fit.
    let cells = g.comp.resident_bytes();
    g.comp.set_resident_budget(cells);
    let tail = [dab_at(100.0, 100.0, 20.0)];
    let refused = try_tail(&mut g, layer, &tail);
    assert!(refused.is_err(), "{refused:?}");
    assert!(mask_of(&g, layer) == before, "a refused tail changes nothing");
    g.comp.set_resident_budget(cells + (4 << 20));
    try_tail(&mut g, layer, &tail).expect("a tail with room for its backup");
    // The backup is paid for: the same tail again needs nothing more, whatever the budget says.
    g.comp.set_resident_budget(cells);
    try_tail(&mut g, layer, &tail).expect("a tail that fits the backup already held");
}
