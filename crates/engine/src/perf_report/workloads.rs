//! The timed engine workloads: the same synthetic picture and the same commands on every machine,
//! so two reports can be compared row by row.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use photocraft_doc::Document;
use rayon::prelude::*;
use serde_json::{Value, json};

use super::timing;
use crate::{EngineError, Result, Session, prefs::Preferences};

/// How much to measure.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// The picture's size in pixels.
    pub size: (u32, u32),
    /// Runs per workload.
    pub runs: usize,
    /// A workload is not started again once it took this long in all.
    pub each: Duration,
    /// Workloads left when the whole set took this long are listed as skipped.
    pub total: Duration,
}

impl Default for Options {
    /// A 12 megapixel photo; under a minute on an ordinary computer, bounded on a slow one.
    fn default() -> Self {
        Self { size: (4000, 3000), runs: 5, each: Duration::from_secs(3), total: Duration::from_secs(90) }
    }
}

impl Options {
    /// Small pictures and one run each, to see that everything works: the times say little.
    pub fn quick() -> Self {
        Self { size: (640, 480), runs: 1, ..Self::default() }
    }
}

/// Who follows a run.
pub trait Watch {
    /// `name` starts, `done` of `total` finished.
    fn step(&self, done: usize, total: usize, name: &str);
    /// Whether to stop.
    fn cancelled(&self) -> bool;
}

/// Follows nothing and never stops.
pub struct Unwatched;

impl Watch for Unwatched {
    fn step(&self, _: usize, _: usize, _: &str) {}
    fn cancelled(&self) -> bool {
        false
    }
}

/// One workload: `prepare` runs untimed before each timed `run`.
struct Workload {
    id: &'static str,
    name: &'static str,
    prepare: fn(&mut Bench) -> Result<()>,
    run: fn(&mut Bench) -> Result<()>,
}

/// What the workloads share.
struct Bench {
    session: Session,
    size: (u32, u32),
    /// The test document and its photo layer, as every editing run starts from them.
    doc: Document,
    photo: u64,
    /// The picture as a JPEG file.
    jpeg: Vec<u8>,
    /// Counts the runs, so that no two set a value to what it already is.
    turn: u32,
}

impl Bench {
    fn command(&mut self, id: &str, params: Value) -> Result<()> {
        self.session.execute(id, params).map(|_| ())
    }

    /// Opens the test document anew, so each run starts from the same picture. Not by Undo: the
    /// user's history limit may keep no step to go back to.
    fn fresh(&mut self) -> Result<()> {
        if let Some(index) = self.session.active_index() {
            // Freed here, not on the release thread, which would run beside the timed work.
            drop(self.session.close(index));
        }
        self.session.add_document(self.doc.clone(), None);
        self.command("layer.select", json!({"layer": self.photo}))
    }

    fn document(&self) -> Result<&Document> {
        self.session.active().map(|st| &*st.doc).ok_or(EngineError::NoDocument)
    }
}

fn ready(_: &mut Bench) -> Result<()> {
    Ok(())
}

/// A fixed amount of arithmetic on one core.
fn spin(seed: u64) -> u64 {
    (0..20_000_000u64).fold(seed | 1, |x, i| (x ^ (x >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9).wrapping_add(i))
}

/// The picture's file, decoded into a new document.
fn open(bytes: &[u8]) -> Result<Document> {
    photocraft_io::import("test.jpg", bytes).map(|r| r.document).map_err(|e| EngineError::Other(e.to_string()))
}

/// Writes and removes a 64 MB file in the temporary folder.
fn write_file(_: &mut Bench) -> Result<()> {
    use std::io::Write;
    let failed = |e: std::io::Error| EngineError::Other(format!("temporary file: {}", e.kind()));
    static WRITES: AtomicU32 = AtomicU32::new(0);
    let nth = WRITES.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("photocraft-perf-{}-{nth}.tmp", std::process::id()));
    let block: Vec<u8> = (0..1u32 << 20).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    // A file that was there before is not this run's to remove.
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(failed)?;
    let written = (0..64).try_for_each(|_| file.write_all(&block)).and_then(|()| file.sync_all());
    drop(file);
    let removed = std::fs::remove_file(&path);
    written.and(removed).map_err(failed)
}

const WORKLOADS: &[Workload] = &[
    Workload {
        id: "machine.oneCore",
        name: "Processor, one core",
        prepare: ready,
        run: |b| {
            std::hint::black_box(spin(u64::from(b.turn)));
            Ok(())
        },
    },
    Workload {
        id: "machine.allCores",
        name: "Processor, the same work on every core",
        prepare: ready,
        run: |b| {
            let turn = u64::from(b.turn);
            let work = |i: usize| spin(turn + i as u64);
            std::hint::black_box((0..rayon::current_num_threads()).into_par_iter().map(work).reduce(|| 0, u64::wrapping_add));
            Ok(())
        },
    },
    Workload { id: "machine.disk", name: "Write a 64 MB file", prepare: ready, run: write_file },
    Workload {
        id: "file.openJpeg",
        name: "Open a JPEG",
        prepare: ready,
        run: |b| {
            std::hint::black_box(open(&b.jpeg)?);
            Ok(())
        },
    },
    Workload {
        id: "file.saveLayered",
        name: "Save a layered PSD",
        prepare: ready,
        run: |b| {
            let saved = photocraft_io::export(b.document()?, "test.psd", &Default::default()).map_err(|e| EngineError::Other(e.to_string()))?;
            std::hint::black_box(saved);
            Ok(())
        },
    },
    Workload {
        id: "canvas.flatten",
        name: "Combine all layers without the graphics card",
        prepare: ready,
        run: |b| {
            let doc = b.document()?;
            std::hint::black_box(photocraft_compose::render(doc, doc.bounds()));
            Ok(())
        },
    },
    Workload {
        id: "paint.softStroke",
        name: "Paint a stroke, soft 300 px brush",
        prepare: Bench::fresh,
        run: |b| {
            let (w, h) = (f64::from(b.size.0), f64::from(b.size.1));
            let points: Vec<_> = (0..40).map(|i| f64::from(i) / 39.0).map(|t| json!([w * (0.1 + 0.8 * t), h * (0.5 + 0.3 * (t * 9.0).sin())])).collect();
            b.command("paint.stroke", json!({"points": points, "size": 300, "hardness": 0.0, "color": "#c03020"}))
        },
    },
    Workload {
        id: "layer.opacity",
        name: "Change a layer's opacity",
        prepare: ready,
        run: |b| {
            let opacity = if b.turn.is_multiple_of(2) { 0.6 } else { 0.9 };
            b.command("layer.setProps", json!({"opacity": opacity}))
        },
    },
    Workload { id: "layer.duplicate", name: "Duplicate a layer", prepare: Bench::fresh, run: |b| b.command("layer.duplicate", json!({})) },
    Workload {
        id: "filter.gaussianBlur",
        name: "Gaussian Blur, 20 px",
        prepare: Bench::fresh,
        run: |b| b.command("filter.blur.gaussianBlur", json!({"radius": 20})),
    },
    Workload {
        id: "filter.unsharpMask",
        name: "Unsharp Mask",
        prepare: Bench::fresh,
        run: |b| b.command("filter.sharpen.unsharpMask", json!({"amount": 120, "radius": 1.5, "threshold": 3})),
    },
    Workload { id: "filter.reduceNoise", name: "Reduce Noise", prepare: Bench::fresh, run: |b| b.command("filter.noise.reduceNoise", json!({"strength": 6})) },
    Workload {
        id: "adjust.curves",
        name: "Curves",
        prepare: Bench::fresh,
        run: |b| b.command("image.adjustments.curves", json!({"points": [[0, 0], [128, 150], [255, 255]]})),
    },
    Workload {
        id: "filter.rawDevelop",
        name: "RAW Develop filter, several settings",
        prepare: Bench::fresh,
        run: |b| b.command("filter.cameraRaw", json!({"exposure": 0.5, "shadows": 40, "clarity": 20, "sharpenAmount": 40})),
    },
    Workload { id: "transform.rotate", name: "Turn a layer by 7 degrees", prepare: Bench::fresh, run: |b| b.command("edit.transform", json!({"rotate": 7})) },
    Workload {
        id: "image.resize",
        name: "Image Size to a half",
        prepare: Bench::fresh,
        run: |b| {
            let (w, h) = b.size;
            b.command("image.imageSize", json!({"width": w / 2, "height": h / 2}))
        },
    },
];

/// A photo-like picture (gradients, soft light, fine noise) as a JPEG file.
fn picture(w: u32, h: u32) -> Result<Vec<u8>> {
    let mut pixels = vec![0u8; w as usize * h as usize * 3];
    pixels.par_chunks_mut(w as usize * 3).enumerate().for_each(|(y, row)| {
        for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let noise = ((x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) % 997) as f32 / 997.0 - 0.5;
            let light = (-(((fx - 0.4) * 3.0).powi(2) + ((fy - 0.55) * 4.0).powi(2))).exp();
            let colour = [0.35 + 0.4 * light, 0.3 + 0.2 * (fx * 40.0).sin().abs(), 0.25 + 0.5 * fy];
            for (sample, v) in pixel.iter_mut().zip(colour) {
                *sample = ((v + noise * 0.08).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    });
    let image = photocraft_codecs::Image::from_raw(w, h, photocraft_codecs::ChannelLayout::Rgb, photocraft_codecs::SampleType::U8, pixels)
        .map_err(|e| EngineError::Other(e.to_string()))?;
    photocraft_codecs::encode(&image, photocraft_codecs::Format::Jpeg, &Default::default()).map_err(|e| EngineError::Other(e.to_string()))
}

/// A session with only the settings that bear on speed or that `Session::apply_prefs` sets for the
/// whole process (memory, scratch disk, missing glyphs), so the user's own session keeps them. The
/// user's script events or history log must not see these runs.
fn session(user: &Preferences) -> Session {
    let mut s = Session::new();
    s.edit_prefs(|prefs| {
        prefs.performance = user.performance.clone();
        prefs.scratch_disks = user.scratch_disks.clone();
        prefs.type_ = user.type_.clone();
    });
    s
}

/// The test document, `w` × `h` pixels, and its photo layer's id: the picture as Background and as a
/// layer above it, a text layer and a Levels layer.
fn document(jpeg: &[u8], prefs: &Preferences, h: u32) -> Result<(Document, u64)> {
    let mut s = session(prefs);
    s.add_document(open(jpeg)?, None);
    s.execute("layer.duplicate", json!({}))?;
    let photo = s.active().and_then(|st| st.active_layer).map(|l| l.0).ok_or(EngineError::NoDocument)?;
    s.execute("type.create", json!({"x": h / 8, "y": h / 4, "text": "PhotoCraft", "size": (h / 12).max(12)}))?;
    s.execute("layer.newAdjustmentLayer.levels", json!({"inBlack": 8, "inWhite": 245, "gamma": 1.05}))?;
    let state = s.active().ok_or(EngineError::NoDocument)?;
    Ok(((*state.doc).clone(), photo))
}

/// The document the window's frame tests work on, `w` × `h` pixels, and its photo layer's id.
pub fn window_document(prefs: &Preferences, w: u32, h: u32) -> Result<(Document, u64)> {
    document(&picture(w, h)?, prefs, h)
}

/// Runs every workload under the user's settings `prefs`. A workload that fails is a row with
/// its `error`; one the time limit left out says `skipped`. `Cancelled` when `watch` stops it.
pub fn run(prefs: &Preferences, options: &Options, watch: &dyn Watch) -> Result<Value> {
    let total = WORKLOADS.len();
    watch.step(0, total, "Preparing");
    let (w, h) = options.size;
    let jpeg = picture(w, h)?;
    let (doc, photo) = document(&jpeg, prefs, h)?;
    let started = Instant::now();
    let mut rows = Vec::with_capacity(total);
    for (done, workload) in WORKLOADS.iter().enumerate() {
        if watch.cancelled() {
            return Err(EngineError::Cancelled);
        }
        let mut row = json!({"id": workload.id, "name": workload.name});
        if started.elapsed() > options.total {
            row["skipped"] = json!("time limit");
            rows.push(row);
            continue;
        }
        watch.step(done, total, workload.name);
        let mut samples = Vec::new();
        // Each workload has its own session: one that fails halfway, or its history, can't slow the next.
        let mut bench = Bench { session: session(prefs), size: options.size, doc: doc.clone(), photo, jpeg: jpeg.clone(), turn: 0 };
        let outcome = bench.fresh().and_then(|()| {
            let mut spent = Duration::ZERO;
            while samples.len() < options.runs.max(1) && spent < options.each && !watch.cancelled() {
                bench.turn += 1;
                (workload.prepare)(&mut bench)?;
                let start = Instant::now();
                (workload.run)(&mut bench)?;
                let took = start.elapsed();
                spent += took;
                samples.push(took.as_secs_f64() * 1000.0);
            }
            Ok(())
        });
        if let Err(e) = outcome {
            row["error"] = json!(e.to_string());
        }
        row["time"] = timing(&samples);
        rows.push(row);
    }
    watch.step(total, total, "");
    if watch.cancelled() {
        return Err(EngineError::Cancelled);
    }
    Ok(json!({"width": w, "height": h, "seconds": started.elapsed().as_secs(), "rows": rows}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every workload does its work: a renamed command or parameter would otherwise only show up
    /// as an error row in a user's report.
    #[test]
    fn every_workload_runs() {
        let options = Options { size: (320, 240), runs: 2, ..Options::quick() };
        let report = run(&Preferences::default(), &options, &Unwatched).unwrap();
        let rows = report["rows"].as_array().unwrap();
        assert_eq!(rows.len(), WORKLOADS.len());
        for row in rows {
            assert!(row.get("error").is_none() && row.get("skipped").is_none(), "{row}");
            assert!(row["time"]["samples"].as_u64() >= Some(1), "{row}");
        }
    }

    #[test]
    fn an_editing_run_starts_from_the_same_picture_without_any_history() {
        let mut user = Preferences::default();
        user.performance.history_states = 1;
        let jpeg = picture(64, 48).unwrap();
        let (doc, photo) = document(&jpeg, &user, 48).unwrap();
        let mut bench = Bench { session: session(&user), size: (64, 48), doc, photo, jpeg, turn: 0 };
        for _ in 0..3 {
            bench.fresh().unwrap();
            assert_eq!(bench.document().unwrap().layers.len(), bench.doc.layers.len());
            bench.command("layer.duplicate", json!({})).unwrap();
            assert!(bench.document().unwrap().layers.len() > bench.doc.layers.len());
        }
    }

    /// `apply_prefs` sets these for the whole process, the user's open session included.
    #[test]
    fn a_workloads_session_keeps_the_users_process_wide_settings() {
        let mut user = Preferences::default();
        user.scratch_disks.size_limit_mb = 4321;
        user.type_.missing_glyph_protection = false;
        user.performance.history_states = 7;
        let bench = session(&user);
        assert_eq!(bench.prefs().scratch_disks, user.scratch_disks);
        assert!(!bench.prefs().type_.missing_glyph_protection());
        assert_eq!(bench.prefs().performance.history_states, 7);
    }

    #[test]
    fn a_cancelled_run_is_no_report() {
        struct Stop;
        impl Watch for Stop {
            fn step(&self, _: usize, _: usize, _: &str) {}
            fn cancelled(&self) -> bool {
                true
            }
        }
        assert!(matches!(run(&Preferences::default(), &Options::quick(), &Stop), Err(EngineError::Cancelled)));
    }
}
