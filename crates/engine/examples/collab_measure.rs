//! The four numbers the live-session plan asks for, measured on one machine.
//!
//! `docs/collab/STATUS.md` ("Next session" §2) asks for the size of a real stroke's `Patch`, the
//! cost of `Document::clone`, the compositor on a 100 MP image, and whether two builds of the
//! brush engine agree on a stroke's pixels. This example produces the first three from the real
//! engine (`paint.stroke` through a `Session`) and the same adapter the live session uses
//! (`diff`, `frame`, `wire`), and prints the fourth as a digest. `stroke_digest` in the paint
//! crate is the cross-platform half: the same inputs built for another OS.
//!
//! Everything below measures what ships; nothing here changes a delta's meaning.
//!
//! ```sh
//! cargo run --release -p photocraft-engine --example collab_measure -- [options]
//!
//! --compose N     side of the square composited image in pixels (default 10000 = 100 MP)
//! --clone-runs N  Document::clone samples (default 200)
//! --json PATH     write the report as JSON (default target/collab-measure.json)
//! ```

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use photocraft_collab_adapter::{Actor, ChangeSet, Edit, TileDelta, UndoLog, apply, diff, frame, wire};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent, LayerId, LayerMask, Size};
use photocraft_engine::Session;
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::{Surface, from_rgba};
use photocraft_testkit::perf::{RssSampler, Summary, current_rss_bytes};
use serde_json::{Value, json};

const CANVAS: (u32, u32) = (4000, 3000);

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

// ---- the 100 MP document ---------------------------------------------------------------------

fn filled(name: &str, format: PixelFormat, rect: Rect, rgba: [f32; 4]) -> Layer {
    let mut layer = Layer::raster(name, format);
    if let Some(surface) = layer.surface_mut() {
        surface.fill_rect(rect, &from_rgba(&format, rgba));
    }
    layer
}

/// A document of `n × n` px with the shapes a composite actually meets: a filled background, a
/// few painted bands, a masked child in a group and an adjustment layer. Tiles that nothing
/// touched stay unallocated, as in a real document.
fn hundred_mp(n: i32) -> Document {
    let mut doc = Document::new("collab measure", Size::new(n as u32, n as u32), ColorMode::Rgb, SampleType::U8);
    let format = doc.pixel_format();
    let all = Rect::new(0, 0, n, n);
    doc.layers.push(filled("Background", format, all, [0.12, 0.2, 0.35, 1.0]));

    let mut paint = Layer::raster("Paint", format);
    if let Some(surface) = paint.surface_mut() {
        for i in 0..8 {
            let x = (i * n) / 8;
            let color = if i % 2 == 0 { [0.8, 0.3, 0.2, 1.0] } else { [0.2, 0.6, 0.8, 1.0] };
            surface.fill_rect(Rect::new(x, 0, x + 96, n), &from_rgba(&format, color));
        }
        for i in 0..64 {
            let x = (i * 137) % (n - 96);
            let y = (i * 211) % (n - 96);
            surface.fill_rect(Rect::new(x, y, x + 64, y + 64), &from_rgba(&format, [0.9, 0.85, 0.2, 1.0]));
        }
    }
    doc.layers.push(paint);

    let mut child = filled("Masked", format, Rect::new(0, 0, n / 2, n / 2), [0.4, 0.7, 0.3, 1.0]);
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(Rect::new(n / 4, n / 4, n / 2, n / 2), &[0.5f32]);
    child.mask = Some(mask);
    let mut group = Layer::group("Group", vec![child]);
    group.opacity = 0.7;
    doc.layers.push(group);

    doc.layers.push(Layer::new("Curves", LayerContent::Adjustment(Adjustment::identity_curves())));
    doc
}

fn surface_bytes(surface: &Surface) -> (u64, u64) {
    surface.tiles().fold((0, 0), |(tiles, bytes), (_, tile)| (tiles + 1, bytes + tile.bytes().len() as u64))
}

/// Allocated tiles and their bytes in every raster surface, masks included, recursively.
fn allocated(layers: &[Layer]) -> (u64, u64) {
    layers.iter().fold((0, 0), |(tiles, bytes), layer| {
        let own = layer.surface().map(surface_bytes).unwrap_or_default();
        let mask = layer.mask.as_ref().map(|m| surface_bytes(&m.surface)).unwrap_or_default();
        let children = layer.children().map(allocated).unwrap_or_default();
        (tiles + own.0 + mask.0 + children.0, bytes + own.1 + mask.1 + children.1)
    })
}

fn shared_tiles(a: &[Layer], b: &[Layer]) -> (u64, u64) {
    let mut counts = (0, 0);
    for (la, lb) in a.iter().zip(b) {
        if let (Some(sa), Some(sb)) = (la.surface(), lb.surface()) {
            counts = share_surface(sa, sb, counts);
        }
        if let (Some(ma), Some(mb)) = (la.mask.as_ref(), lb.mask.as_ref()) {
            counts = share_surface(&ma.surface, &mb.surface, counts);
        }
        if let (Some(ca), Some(cb)) = (la.children(), lb.children()) {
            let (shared, total) = shared_tiles(ca, cb);
            counts = (counts.0 + shared, counts.1 + total);
        }
    }
    counts
}

fn share_surface(a: &Surface, b: &Surface, mut counts: (u64, u64)) -> (u64, u64) {
    for (coord, tile) in a.tiles() {
        counts.1 += 1;
        if b.tile(*coord).is_some_and(|other| Arc::ptr_eq(tile, other)) {
            counts.0 += 1;
        }
    }
    counts
}

// ---- Document::clone -------------------------------------------------------------------------

fn clone_bench(doc: &Document, runs: usize) -> (Summary, (u64, u64)) {
    for _ in 0..3 {
        std::hint::black_box(doc.clone());
    }
    let mut samples = Vec::with_capacity(runs);
    let mut kept = None;
    for _ in 0..runs.max(1) {
        let started = Instant::now();
        let clone = doc.clone();
        samples.push(started.elapsed().as_secs_f64() * 1e3);
        kept = Some(clone);
    }
    let sharing = kept.as_ref().map(|clone| shared_tiles(&doc.layers, &clone.layers)).unwrap_or_default();
    (Summary::of(&samples).unwrap_or(Summary { n: 0, p50: f64::NAN, p95: f64::NAN, max: f64::NAN }), sharing)
}

/// The first write through a clone copies the one tile it touches; time that copy alone.
fn cow_write(doc: &Document, layer: LayerId, n: i32) -> Summary {
    let format = doc.pixel_format();
    let pixel = from_rgba(&format, [1.0, 1.0, 1.0, 1.0]);
    let mut samples = Vec::new();
    for i in 0..128 {
        let mut clone = doc.clone();
        let x = ((i * 251) % (n - 32)).max(0);
        let y = ((i * 173) % (n - 32)).max(0);
        let started = Instant::now();
        if let Some(surface) = clone.layer_mut(layer).and_then(Layer::surface_mut) {
            surface.fill_rect(Rect::new(x, y, x + 16, y + 16), &pixel);
        }
        samples.push(started.elapsed().as_secs_f64() * 1e3);
    }
    Summary::of(&samples).unwrap_or(Summary { n: 0, p50: f64::NAN, p95: f64::NAN, max: f64::NAN })
}

// ---- a real paint.stroke ---------------------------------------------------------------------

struct StrokeRun {
    before: Arc<Document>,
    after: Arc<Document>,
    engine_ms: f64,
}

/// The `before`/`after` pair of the stroke's history step, taken from the edit observer.
type EditSink = Arc<Mutex<Option<(Arc<Document>, Arc<Document>)>>>;

fn pressure_points() -> Value {
    // A pen drag with a pressure ramp; integer arithmetic keeps the input identical everywhere.
    let points: Vec<[f64; 3]> = (0..96)
        .map(|i| {
            let x = 300.0 + f64::from(i) * 17.0;
            let y = 1500.0 + f64::from((i * 37) % 600);
            [x, y, 0.35 + f64::from((i * 7) % 13) / 20.0]
        })
        .collect();
    json!(points)
}

fn run_stroke(points: &Value, size: f64) -> Result<StrokeRun, String> {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": CANVAS.0, "height": CANVAS.1, "depth": 8, "mode": "rgb"})).map_err(|e| e.to_string())?;
    session.execute("layer.new.layer", json!({})).map_err(|e| e.to_string())?;
    let sink: EditSink = Arc::new(Mutex::new(None));
    let observed = Arc::clone(&sink);
    session.add_edit_observer(Arc::new(move |label, before, after| {
        // `paint.stroke` reports its history step as "Brush Tool"; nothing else runs after the
        // observer is attached, so any edit here is the stroke.
        if (label == "Brush Tool" || label == "paint.stroke")
            && let Ok(mut slot) = observed.lock()
        {
            *slot = Some((Arc::clone(before), Arc::clone(after)));
        }
    }));
    let params = json!({
        "points": points,
        "size": size,
        "hardness": 0.7,
        "opacity": 0.9,
        "flow": 0.65,
        "spacing": 0.12,
        "brush": {"pressureSize": true, "pressureOpacity": true},
        "color": "#c03020",
    });
    let started = Instant::now();
    session.execute("paint.stroke", params).map_err(|e| e.to_string())?;
    let engine_ms = started.elapsed().as_secs_f64() * 1e3;
    let (before, after) = sink.lock().ok().and_then(|mut slot| slot.take()).ok_or("paint.stroke emitted no edit?")?;
    Ok(StrokeRun { before, after, engine_ms })
}

#[derive(Default)]
struct TileStats {
    tiles: u64,
    patches: u64,
    replaces: u64,
    pixels: u64,
    raw_bytes: u64,
}

fn tile_stats(set: &ChangeSet) -> TileStats {
    let mut stats = TileStats::default();
    for delta in &set.tiles {
        stats.tiles += 1;
        match delta {
            TileDelta::Patch { patch, .. } => {
                stats.patches += 1;
                stats.pixels += patch.indices.len() as u64;
                let indices = 4 * patch.indices.len() as u64;
                stats.raw_bytes += 1 + 3 + 1 + patch.default.len() as u64 + 4 + indices + 4 + patch.pixels.len() as u64;
            }
            TileDelta::Replace { image, .. } => {
                stats.replaces += 1;
                stats.raw_bytes += 1 + 1 + 3 + 1 + image.default.len() as u64 + 4 + image.bytes.len() as u64;
            }
        }
    }
    stats
}

fn undo_bytes(log: &UndoLog) -> u64 {
    let Some(history) = log.history(Actor(1)) else { return 0 };
    history
        .undo_steps()
        .iter()
        .flat_map(|step| &step.tiles)
        .map(|tile| {
            let indices = 4 * tile.indices.len() as u64;
            tile.default.len() as u64 + indices + tile.before.len() as u64 + tile.after.len() as u64
        })
        .sum()
}

fn stroke_report(run: &StrokeRun) -> Result<Value, Box<dyn std::error::Error>> {
    let set = diff(&run.before, &run.after).map_err(|e| e.to_string())?;
    let stats = tile_stats(&set);
    let (doc_tiles, doc_bytes) = allocated(&run.before.layers);

    let started = Instant::now();
    let frames = frame::encode_batch(&set.tiles, frame::DEFAULT_FRAME_LIMIT).map_err(|e| e.to_string())?;
    let encode_ms = started.elapsed().as_secs_f64() * 1e3;
    let frame_bytes: usize = frames.iter().map(Vec::len).sum();
    let base64_bytes: usize = frames.iter().map(|f| wire::b64_encode(f).len()).sum();

    let started = Instant::now();
    let edit = Edit::new("paint.stroke", set.clone());
    let wire_edit = wire::WireEdit::from_edit(&edit).map_err(|e| e.to_string())?;
    let text = wire::encode(&wire_edit).map_err(|e| e.to_string())?;
    let wire_ms = started.elapsed().as_secs_f64() * 1e3;

    let mut replica = (*run.before).clone();
    let started = Instant::now();
    apply(&mut replica, &set).map_err(|e| e.to_string())?;
    let apply_ms = started.elapsed().as_secs_f64() * 1e3;
    let converged = diff(&replica, &run.after).map_err(|e| e.to_string())?.is_empty();

    let mut log = UndoLog::default();
    log.record(Actor(1), 1, &run.before, &set, &run.after).map_err(|e| e.to_string())?;

    let canvas = u64::from(CANVAS.0) * u64::from(CANVAS.1);
    Ok(json!({
        "engine_ms": run.engine_ms,
        "tiles": stats.tiles,
        "patches": stats.patches,
        "replaces": stats.replaces,
        "tile_size": TILE_SIZE,
        "changed_pixels": stats.pixels,
        "changed_share_of_canvas": stats.pixels as f64 / canvas as f64,
        "raw_patch_bytes": stats.raw_bytes,
        "frame_bytes": frame_bytes,
        "frames": frames.len(),
        "base64_bytes": base64_bytes,
        "wire_text_bytes": text.len(),
        "wire_encode_ms": wire_ms,
        "frame_encode_ms": encode_ms,
        "apply_ms": apply_ms,
        "converged": converged,
        "undo_retained_bytes": undo_bytes(&log),
        "document_tiles": doc_tiles,
        "document_tile_bytes": doc_bytes,
        "tile_share_of_document": stats.tiles as f64 / doc_tiles.max(1) as f64,
    }))
}

// ---- the digest a second platform can compare ------------------------------------------------

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn mix(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(FNV_PRIME);
    }
}

fn surface_digest(surface: &Surface, h: &mut u64) {
    mix(h, &surface.format().bytes_per_pixel().to_le_bytes());
    for (coord, tile) in surface.tiles() {
        mix(h, &coord.tx.to_le_bytes());
        mix(h, &coord.ty.to_le_bytes());
        mix(h, &tile.bytes());
    }
}

fn layer_digest(layers: &[Layer], h: &mut u64) {
    for layer in layers {
        mix(h, layer.name.as_bytes());
        mix(h, &[u8::from(layer.visible)]);
        mix(h, &layer.opacity.to_bits().to_le_bytes());
        if let Some(surface) = layer.surface() {
            surface_digest(surface, h);
        }
        if let Some(mask) = &layer.mask {
            surface_digest(&mask.surface, h);
        }
        if let Some(children) = layer.children() {
            layer_digest(children, h);
        }
    }
}

fn document_digest(doc: &Document) -> u64 {
    let mut h = FNV_OFFSET;
    layer_digest(&doc.layers, &mut h);
    h
}

fn determinism(points: &Value, size: f64) -> Result<(u64, u64, u64), String> {
    let first = run_stroke(points, size)?;
    let second = run_stroke(points, size)?;
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().map_err(|e| e.to_string())?;
    let serial = pool.install(|| run_stroke(points, size))?;
    Ok((document_digest(&first.after), document_digest(&second.after), document_digest(&serial.after)))
}

// ---- main ------------------------------------------------------------------------------------

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let n: i32 = arg(&args, "--compose").and_then(|v| v.parse().ok()).unwrap_or(10_000);
    let clone_runs: usize = arg(&args, "--clone-runs").and_then(|v| v.parse().ok()).unwrap_or(200);
    let json_path = arg(&args, "--json").unwrap_or_else(|| "target/collab-measure.json".to_owned());

    println!("collab_measure {} {} rayon_threads={}", std::env::consts::OS, std::env::consts::ARCH, rayon::current_num_threads());
    let baseline = current_rss_bytes().unwrap_or(0);
    println!("rss baseline: {:.0} MiB", mb(baseline));

    let doc = hundred_mp(n);
    let (doc_tiles, doc_bytes) = allocated(&doc.layers);
    println!("document {n}x{n}: {} layers, {doc_tiles} tiles, {:.0} MiB of tile bytes", doc.layers.len(), mb(doc_bytes));

    let sampler = RssSampler::start(Duration::from_millis(2));
    sampler.reset();
    let (clone, (shared, total)) = clone_bench(&doc, clone_runs);
    let clone_peak = sampler.peak().unwrap_or(0);
    println!(
        "Document::clone: p50 {:.3} ms, p95 {:.3} ms, max {:.3} ms; {shared}/{total} tiles shared by Arc; rss peak {:.0} MiB",
        clone.p50,
        clone.p95,
        clone.max,
        mb(clone_peak)
    );

    let cow = cow_write(&doc, doc.layers[1].id, n);
    println!("first write through a clone (one 256 px tile copied): p50 {:.3} ms, p95 {:.3} ms", cow.p50, cow.p95);

    let rect = Rect::new(0, 0, n, n);
    sampler.reset();
    let started = Instant::now();
    let buffer = photocraft_compose::render(&doc, rect);
    let compose_ms = started.elapsed().as_secs_f64() * 1e3;
    let compose_peak = sampler.peak().unwrap_or(0);
    let compose_pixels = buffer.px.len() as u64;
    let compose_bytes = compose_pixels * 16;
    let sample = buffer.get(n / 2, n / 2);
    drop(buffer);
    println!(
        "compose {n}x{n}: {compose_ms:.1} ms, {compose_pixels} px, {:.0} MiB RGBA f32; rss peak {:.0} MiB; centre pixel {sample:?}",
        mb(compose_bytes),
        mb(compose_peak)
    );
    drop(doc);

    let drag = pressure_points();
    let dab = json!([[400.0, 400.0, 0.8]]);
    let drag_run = run_stroke(&drag, 48.0)?;
    let dab_run = run_stroke(&dab, 48.0)?;
    let drag_report = stroke_report(&drag_run)?;
    let dab_report = stroke_report(&dab_run)?;
    println!("real stroke (96-point pen drag, 48 px round brush): {drag_report}");
    println!("single dab (48 px): {dab_report}");

    let (first, second, serial) = determinism(&drag, 48.0)?;
    println!("paint.stroke digest: run1=0x{first:016x} run2=0x{second:016x} one_thread=0x{serial:016x}");
    if first != second || first != serial {
        return Err("paint.stroke is not deterministic in this build".into());
    }

    let report = json!({
        "host": {"os": std::env::consts::OS, "arch": std::env::consts::ARCH, "rayon_threads": rayon::current_num_threads()},
        "baseline_rss_bytes": baseline,
        "document": {"width": n, "height": n, "layers": drag_run.after.layers.len(), "tiles": doc_tiles, "tile_bytes": doc_bytes},
        "document_clone": {"p50_ms": clone.p50, "p95_ms": clone.p95, "max_ms": clone.max, "shared_tiles": shared, "tiles": total, "rss_peak_bytes": clone_peak},
        "cow_write": {"p50_ms": cow.p50, "p95_ms": cow.p95},
        "compose": {"width": n, "height": n, "ms": compose_ms, "pixels": compose_pixels, "bytes": compose_bytes, "rss_peak_bytes": compose_peak},
        "stroke_drag": drag_report,
        "stroke_dab": dab_report,
        "paint_digest": {"run1": format!("{first:016x}"), "run2": format!("{second:016x}"), "one_thread": format!("{serial:016x}")},
    });
    if let Some(parent) = std::path::Path::new(&json_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&json_path, serde_json::to_string_pretty(&report)?)?;
    println!("report written to {json_path}");
    Ok(())
}
