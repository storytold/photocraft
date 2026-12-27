//! How long releasing the pen holds up the UI thread for an overlay Brush stroke
//! (`LiveStroke::begin_overlay`), with the commit's composite on the UI thread (`sync`, as #17082
//! left it) or on the stroke's paint thread (`async`, the canvas's `PendingStroke`).
//!
//! `cargo run --release -p photocraft-automation --features gpu --example bench_pen_up -- <sync|async|cpu-live|gpu-live> <size> <hardness> <dabs> [--pace-ms MS] [--smoothing PERCENT] [--catch-up]`
//!
//! The document, stroke and display sink are `bench_live_stroke_gpu`'s: 4928x3280, a white
//! background under a pixel layer of non-uniform content, the zigzag at spacing 0.25. The stroke
//! is painted untimed, then its last step is rendered on the GPU, as the canvas showed it.
//!
//! - `sync`: the release frame runs `LiveStroke::into_commit` (the whole stroke's CPU composite),
//!   `paint.stroke`, then renders what the canvas redraws at release (the relayout damage and the
//!   overlay's bounds). The next frame can start only after all of it.
//! - `async`: the release frame hands the stroke to a thread for `into_commit` and waits at most
//!   `STROKE_COMMIT_WAIT` for it, as `commit_brush_stroke` does; a commit ready by then lands in
//!   that frame. Otherwise the canvas shows the live document, which is already on the GPU, and the
//!   landing frame, which starts on the worker's repaint request (not on a 60 Hz boundary), runs
//!   `paint.stroke` and renders the release damage.
//!
//! - `cpu-live` and `gpu-live` run the whole stroke as the canvas does (#17133 phase 2): the points
//!   go to a paint thread frame by frame, the UI thread waits at most `STROKE_COMMIT_WAIT` for the
//!   step, renders its damage on the GPU and waits for the GPU. `cpu-live` is the CPU overlay
//!   stroke (`begin_overlay`; the thread rasterises each step and the pen-up is `async`'s). In
//!   `gpu-live` the thread makes only the dabs (`begin_gpu`); the UI thread stamps them into the
//!   compositor's external mask and asks for the coverage tiles that went calm, the thread polls
//!   and feeds them, and at pen-up the thread hands the UI thread the last stamps and the request
//!   for every tile left, waits for it, then makes the commit. The canvas itself (egui) is not
//!   driven: each frame is the step's wait, the stamps and tile requests, the compositor's render
//!   of the step's damage into a display-sized texture and the wait for the GPU.
//!
//! Printed: `release_frame_ms` (the UI thread's time from pen-up to the next frame it can draw),
//! `landing_frame_ms` (async: the frame that shows the committed pixels) and
//! `pen_up_to_committed_ms` (from pen-up until the committed pixels are on the GPU). The live
//! modes add `frame_ms` (the UI thread's time per frame during the stroke: mean, p95, max).
use photocraft_engine::Session;
use photocraft_engine::brush_cmds::{LiveCommit, LiveStroke, LiveStrokeExt};
use photocraft_engine::paint::{StrokePoint, TipGeometry};
use photocraft_geom::Rect;
use photocraft_gpu::{Compositor, GpuDab, MaskReadback};
use serde_json::json;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

const W: i32 = 4928;
const H: i32 = 3280;
/// The canvas's wait for the commit in the release frame (`PhotocraftApp::stroke_commit_wait`).
const STROKE_COMMIT_WAIT: Duration = Duration::from_millis(6);

/// Pushes a coverage tile stays untouched before the `gpu-live` stroke reads it back (the canvas's `CALM_PUSHES`).
const CALM_PUSHES: u64 = 4;
/// How long the `gpu-live` stroke's end waits for its read-backs (the canvas's `FINAL_READBACK_WAIT`).
const FINAL_READBACK_WAIT: Duration = Duration::from_secs(5);

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// Records a copy of each chunk into a display-sized texture, so the render's output is consumed.
struct Display {
    tex: Option<wgpu::Texture>,
}

impl Display {
    fn sink(&mut self, device: &wgpu::Device, enc: &mut wgpu::CommandEncoder, out: photocraft_gpu::ChunkOut<'_>) {
        let (dw, dh) = (2048u32, 1536u32);
        let tex = self.tex.get_or_insert_with(|| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("bench_display"),
                size: wgpu::Extent3d { width: dw, height: dh, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: out.texture.format(),
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        });
        let size = wgpu::Extent3d { width: out.rect.width().min(dw), height: out.rect.height().min(dh), depth_or_array_layers: 1 };
        enc.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo { texture: out.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            size,
        );
    }
}

fn wait(device: &wgpu::Device) -> Result<(), Box<dyn std::error::Error>> {
    device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None })?;
    Ok(())
}

/// What a landing's time went to, in ms.
struct Landing {
    offer: f64,
    execute: f64,
    damage: f64,
    render: f64,
    gpu_wait: f64,
}

impl std::fmt::Display for Landing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { offer, execute, damage, render, gpu_wait } = self;
        write!(f, "landing_phases_ms offer={offer:.2} execute={execute:.2} damage={damage:.2} render={render:.2} gpu_wait={gpu_wait:.2}")
    }
}

/// The release frame's tail: commit the stroke with the live pixels, then render what the canvas
/// redraws at release. Returns the time it took, the MB it uploaded and its phases, for the caller
/// to print once its own timers have stopped.
fn land(
    s: &mut Session,
    commit: photocraft_engine::brush_cmds::LiveCommit,
    params: serde_json::Value,
    overlay: Rect,
    gpu: (&mut Compositor, &wgpu::Device, &wgpu::Queue, &mut Display),
) -> Result<(f64, f64, Landing), Box<dyn std::error::Error>> {
    let (comp, device, queue, display) = gpu;
    let t = Instant::now();
    let before = s.active().ok_or("no document")?.doc.clone();
    s.offer_live_commit(commit);
    let t_offer = ms(t);
    let t1 = Instant::now();
    let result = s.execute("paint.stroke", params)?;
    assert!(result.get("fromLive").is_some(), "the commit did not take the live pixels");
    let t_exec = ms(t1);
    let t2 = Instant::now();
    let doc = s.active().ok_or("no document")?.doc.clone();
    let damage = photocraft_compose::relayout_damage(&before, &doc).union(&overlay);
    let t_damage = ms(t2);
    let (mut mb, mut t_render, mut t_wait) = (0.0, 0.0, 0.0);
    if !damage.is_empty() {
        let t3 = Instant::now();
        let stats = comp.render(device, queue, &doc, damage, |e, o| display.sink(device, e, o))?;
        t_render = ms(t3);
        let t4 = Instant::now();
        wait(device)?;
        t_wait = ms(t4);
        mb = stats.bytes_uploaded as f64 / 1e6;
    }
    let phases = Landing { offer: t_offer, execute: t_exec, damage: t_damage, render: t_render, gpu_wait: t_wait };
    Ok((ms(t), mb, phases))
}

/// A dab as the stamping shader takes it.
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

/// Coverage tiles asked for, and the epoch they were asked at.
type Asked = (Vec<(i32, i32)>, u64);

/// What the UI thread does for a `gpu-live` stroke: the canvas's `GpuWork`.
enum Work {
    Dabs(Vec<GpuDab>),
    Read(Asked),
    /// The smoothing tail to show over the coverage (empty: none).
    Tail(Vec<GpuDab>),
}

/// A step the paint thread made: the points it painted, the rectangle it changed, the document it
/// shows (the CPU stroke's; the GPU stroke's is the preview document) and the work for the UI thread.
struct Step {
    points: usize,
    damage: Rect,
    doc: Option<Arc<photocraft_doc::Document>>,
    work: Vec<Work>,
}

/// The paint thread's pen-up phases, in ms (`at` fields are instants, read against the pen-up).
#[derive(Default, Clone, Copy)]
struct Phases {
    /// `Finish` arrived, the last dabs were made (`finish_dabs`, `unfed_keys`), `Final` was sent.
    finish_recv: Option<Instant>,
    finish_dabs: f64,
    final_sent: Option<Instant>,
    /// `Served` arrived.
    served_recv: Option<Instant>,
    /// The blocking poll's wait and the coverage feed after the handshake.
    poll_wait: f64,
    feed: f64,
    into_commit: f64,
    done_sent: Option<Instant>,
}

/// Paint thread to UI thread.
enum Up {
    Step(Step),
    /// The release: the work left for the UI thread, which the thread waits for.
    Final(Vec<Work>),
    /// The commit and the bounds the stroke showed without its dither.
    Done(Box<Result<(LiveCommit, Rect), String>>, Phases),
}

/// UI thread to paint thread.
enum Down {
    Points(Vec<StrokePoint>),
    Finish,
    Served(bool),
}

/// The paint thread's read-back, for a `gpu-live` stroke.
#[derive(Clone)]
struct Read {
    readback: MaskReadback,
    device: wgpu::Device,
}

/// Returns the time spent in the poll (its wait) and in feeding what it returned, in ms.
fn feed(live: &mut LiveStroke, read: &Option<Read>, wait: Option<Duration>) -> (f64, f64) {
    let mut t = (0.0, 0.0);
    if let Some(r) = read
        && (wait.is_some() || r.readback.in_flight() > 0)
    {
        let p = Instant::now();
        let got = r.readback.poll(&r.device, wait);
        t.0 = ms(p);
        let f = Instant::now();
        for (key, values, tag) in got {
            live.feed_coverage(key, &values, tag);
        }
        t.1 = ms(f);
    }
    t
}

/// The stroke's thread, as the canvas's `PaintThread` is: a step for the points that arrived (all
/// that are queued at once make one), read-backs fed between steps, and at the release the last dabs
/// handed to the UI thread, whose answer the thread waits for before it makes the commit.
fn paint_thread(mut live: LiveStroke, read: Option<Read>, from_ui: Receiver<Down>, to_ui: Sender<Up>) {
    let canvas = live.doc.bounds();
    let mut next: Option<Down> = None;
    loop {
        let message = match next.take() {
            Some(m) => Ok(m),
            None => from_ui.recv_timeout(Duration::from_millis(2)),
        };
        match message {
            Ok(Down::Points(mut points)) => {
                while let Ok(more) = from_ui.try_recv() {
                    match more {
                        Down::Points(m) => points.extend(m),
                        other => {
                            next = Some(other);
                            break;
                        }
                    }
                }
                let step = if read.is_some() {
                    let Ok(dabs) = live.push_dabs(&points) else { return };
                    let dabs: Vec<GpuDab> = dabs.iter().map(gpu_dab).collect();
                    let Ok((tail, redraw)) = live.tail_dabs() else { return };
                    let tail: Vec<GpuDab> = tail.iter().map(gpu_dab).collect();
                    let damage = dabs.iter().fold(redraw, |r, d| r.union(&d.rect)).intersect(&canvas);
                    let (keys, epoch) = live.calm_keys(CALM_PUSHES);
                    let mut work = vec![Work::Dabs(dabs)];
                    if !keys.is_empty() {
                        work.push(Work::Read((keys, epoch)));
                    }
                    work.push(Work::Tail(tail));
                    Step { points: points.len(), damage, doc: None, work }
                } else {
                    let Ok(damage) = live.push(&points) else { return };
                    Step { points: points.len(), damage, doc: Some(live.doc.clone()), work: Vec::new() }
                };
                if to_ui.send(Up::Step(step)).is_err() {
                    return;
                }
            }
            Ok(Down::Finish) => {
                let mut ph = Phases { finish_recv: Some(Instant::now()), ..Phases::default() };
                if read.is_some() {
                    let t = Instant::now();
                    let Ok(last) = live.finish_dabs() else { return };
                    let last = last.iter().map(gpu_dab).collect();
                    // What has arrived by now is fed first, so the last request leaves it out.
                    feed(&mut live, &read, None);
                    let work = vec![Work::Dabs(last), Work::Read(live.unfed_keys())];
                    ph.finish_dabs = ms(t);
                    ph.final_sent = Some(Instant::now());
                    if to_ui.send(Up::Final(work)).is_err() || !matches!(from_ui.recv(), Ok(Down::Served(true))) {
                        return;
                    }
                    ph.served_recv = Some(Instant::now());
                    let waiting = Instant::now();
                    loop {
                        let left = FINAL_READBACK_WAIT.saturating_sub(waiting.elapsed());
                        let (p, f) = feed(&mut live, &read, Some(left.min(Duration::from_millis(100))));
                        ph.poll_wait += p;
                        ph.feed += f;
                        if read.as_ref().is_none_or(|r| r.readback.in_flight() == 0) || left.is_zero() {
                            break;
                        }
                    }
                }
                let bounds = live.overlay_bounds().unwrap_or(Rect::EMPTY);
                let t = Instant::now();
                let result = live.into_commit().map(|c| (c, bounds)).map_err(|e| e.to_string());
                ph.into_commit = ms(t);
                ph.done_sent = Some(Instant::now());
                let _ = to_ui.send(Up::Done(Box::new(result), ph));
                return;
            }
            Ok(Down::Served(_)) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        feed(&mut live, &read, None);
    }
}

/// The GPU the UI thread draws with.
struct Gpu<'a> {
    comp: &'a mut Compositor,
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
}

/// The UI thread's side of a `gpu-live` stroke (the canvas's `GpuUi`).
struct Ui {
    layer: photocraft_doc::LayerId,
    readback: MaskReadback,
    backlog: VecDeque<Asked>,
    /// The 64 px tiles under the tail shown now.
    tail_tiles: std::collections::HashSet<(i32, i32)>,
    /// Tail tiles saved, and tails stamped, so far.
    tail_saved: usize,
    tails: usize,
    /// Time in stamping and in asking for coverage tiles (`run`), in ms, summed.
    t_stamp: f64,
    t_ask: f64,
}

impl Ui {
    /// Stamp the dabs and queue the requests, in order; the requests go to the read-back as far as it
    /// has room, all of them with `all`.
    fn run(&mut self, g: &mut Gpu<'_>, work: Vec<Work>, all: bool) -> Result<(), Box<dyn std::error::Error>> {
        // As the canvas's `GpuUi::run`: dabs take the tail back first, a request is asked for as it
        // comes (before the step's tail), a tail replaced in the same batch is not stamped, and the
        // release's one request replaces the backlog.
        if all && work.iter().any(|w| matches!(w, Work::Read(_))) {
            self.backlog.clear();
        }
        let last_stamp = work.iter().rposition(|w| matches!(w, Work::Dabs(_) | Work::Tail(_)));
        for (i, item) in work.into_iter().enumerate() {
            match item {
                Work::Dabs(dabs) => {
                    let t = Instant::now();
                    self.take_tail_back(g);
                    if !dabs.is_empty() {
                        let mut enc = g.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("bench_stamp") });
                        g.comp.stamp_dabs(g.device, g.queue, &mut enc, self.layer, &dabs)?;
                        g.queue.submit([enc.finish()]);
                    }
                    self.t_stamp += ms(t);
                }
                Work::Read(asked) => {
                    let t = Instant::now();
                    if !asked.0.is_empty() {
                        self.backlog.push_back(asked);
                    }
                    self.ask(g, all)?;
                    self.t_ask += ms(t);
                }
                Work::Tail(dabs) if Some(i) == last_stamp => {
                    let t = Instant::now();
                    self.show_tail(g, &dabs)?;
                    self.t_stamp += ms(t);
                }
                Work::Tail(_) => {}
            }
        }
        let t = Instant::now();
        self.ask(g, all)?;
        self.t_ask += ms(t);
        Ok(())
    }

    fn take_tail_back(&mut self, g: &mut Gpu<'_>) {
        if self.tail_tiles.is_empty() {
            return;
        }
        self.tail_tiles.clear();
        let mut enc = g.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("bench_restore_tail") });
        g.comp.restore_tail(&mut enc, self.layer);
        g.queue.submit([enc.finish()]);
    }

    fn show_tail(&mut self, g: &mut Gpu<'_>, dabs: &[GpuDab]) -> Result<(), Box<dyn std::error::Error>> {
        if dabs.is_empty() {
            self.take_tail_back(g);
            return Ok(());
        }
        self.tail_tiles.clear();
        for d in dabs {
            for ty in d.rect.y0.div_euclid(64)..=(d.rect.y1 - 1).div_euclid(64) {
                for tx in d.rect.x0.div_euclid(64)..=(d.rect.x1 - 1).div_euclid(64) {
                    self.tail_tiles.insert((tx, ty));
                }
            }
        }
        let mut enc = g.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("bench_stamp_tail") });
        self.tail_saved += g.comp.stamp_tail(g.device, g.queue, &mut enc, self.layer, dabs)?;
        self.tails += 1;
        g.queue.submit([enc.finish()]);
        Ok(())
    }

    /// Requests go to the read-back as far as it has room, the oldest first, all of them with `all`;
    /// the tiles under the tail shown wait.
    fn ask(&mut self, g: &mut Gpu<'_>, all: bool) -> Result<(), Box<dyn std::error::Error>> {
        let mut kept = VecDeque::new();
        let mut full = false;
        while let Some((keys, epoch)) = self.backlog.pop_front() {
            if full {
                kept.push_back((keys, epoch));
                continue;
            }
            let (held, mut now): (Vec<_>, Vec<_>) = keys.into_iter().partition(|k| self.tail_tiles.contains(k));
            if !held.is_empty() {
                kept.push_back((held, epoch));
            }
            if now.is_empty() {
                continue;
            }
            let taken = if all {
                self.readback.request_all(g.comp, g.device, g.queue, self.layer, &now, epoch)?;
                now.len()
            } else {
                self.readback.request(g.comp, g.device, g.queue, self.layer, &now, epoch)?
            };
            now.drain(..taken);
            if !now.is_empty() {
                kept.push_back((now, epoch));
                full = true;
            }
        }
        self.backlog = kept;
        Ok(())
    }
}

/// `cpu-live` and `gpu-live`: the stroke frame by frame as the canvas draws it, then the pen-up.
fn live_run(
    gpu_dabs: bool,
    g: &mut Gpu<'_>,
    s: &mut Session,
    mut params: serde_json::Value,
    pts: &[[f64; 3]],
    pace: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut display = Display { tex: None };
    // Warm residency, untimed, as an open canvas has.
    {
        let doc = s.active().ok_or("no document")?.doc.clone();
        g.comp.render(g.device, g.queue, &doc, doc.bounds(), |e, o| display.sink(g.device, e, o))?;
        wait(g.device)?;
    }
    params["points"] = json!([pts[0]]);
    let mut ui = None;
    let (live, mut shown) = if gpu_dabs {
        let (live, first) = LiveStroke::begin_gpu(s, "paint.stroke", &params)?;
        let preview = live.gpu_preview().map_err(|why| format!("the stroke is not a GPU stroke: {why}"))?;
        let precision = g.comp.begin_external_mask(g.device, preview.doc.id, preview.layer, preview.doc.bounds(), None);
        println!("mask_precision={precision:?}");
        let mut state = Ui {
            layer: preview.layer,
            readback: MaskReadback::new(),
            backlog: VecDeque::new(),
            tail_tiles: Default::default(),
            tail_saved: 0,
            tails: 0,
            t_stamp: 0.0,
            t_ask: 0.0,
        };
        let mut live = live;
        let tail = live.tail_dabs()?.0.iter().map(gpu_dab).collect();
        state.run(g, vec![Work::Dabs(first.iter().map(gpu_dab).collect()), Work::Tail(tail)], false)?;
        ui = Some(state);
        (live, preview.doc)
    } else {
        let live = LiveStroke::begin_overlay(s, "paint.stroke", &params)?;
        if !live.is_overlay() {
            return Err("the stroke is not an overlay".into());
        }
        let doc = live.doc.clone();
        (live, doc)
    };
    let seed = live.seed;
    let read = ui.as_ref().map(|u| Read { readback: u.readback.clone(), device: g.device.clone() });
    let (tx, from_ui) = channel();
    let (to_ui, rx) = channel();
    let worker = std::thread::spawn(move || paint_thread(live, read, from_ui, to_ui));

    // The stroke: a point a frame, each frame waiting at most STROKE_COMMIT_WAIT for its step.
    let (mut sent, mut stepped) = (0usize, 0usize);
    let mut frames = Vec::new();
    let (mut t_work, mut t_render) = (0.0, 0.0);
    for (i, p) in pts.iter().enumerate().skip(1) {
        let frame = Instant::now();
        // Timed as the canvas's points are (smoothing lags by time): a point a frame apart.
        let mut point = StrokePoint::new(p[0], p[1], p[2] as f32);
        point.time = i as f64 * pace.as_secs_f64() * 1e3;
        tx.send(Down::Points(vec![point]))?;
        sent += 1;
        let mut damage = Rect::EMPTY;
        let mut waited = false;
        loop {
            let message = if !waited && stepped < sent {
                waited = true;
                rx.recv_timeout(STROKE_COMMIT_WAIT).ok()
            } else {
                rx.try_recv().ok()
            };
            let Some(Up::Step(step)) = message else { break };
            stepped += step.points;
            damage = damage.union(&step.damage);
            if let Some(doc) = step.doc {
                shown = doc;
            }
            if let Some(ui) = ui.as_mut() {
                let t = Instant::now();
                ui.run(g, step.work, false)?;
                t_work += ms(t);
            }
        }
        let t = Instant::now();
        if !damage.is_empty() {
            g.comp.render(g.device, g.queue, &shown, damage, |e, o| display.sink(g.device, e, o))?;
        }
        wait(g.device)?;
        t_render += ms(t);
        frames.push(ms(frame));
        if let Some(rest) = pace.checked_sub(frame.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    // Everything the thread has painted is shown before the pen goes up.
    while stepped < sent {
        let Ok(Up::Step(step)) = rx.recv() else { return Err("the paint thread stopped".into()) };
        stepped += step.points;
        if let Some(ui) = ui.as_mut() {
            ui.run(g, step.work, false)?;
        }
        if let Some(doc) = step.doc {
            shown = doc;
        }
        if !step.damage.is_empty() {
            g.comp.render(g.device, g.queue, &shown, step.damage, |e, o| display.sink(g.device, e, o))?;
        }
        wait(g.device)?;
    }

    // Pen-up: the release frame serves the thread's last work and waits for the commit as the canvas does.
    // The points carry the times they were sent with, as the canvas's do (index 6).
    let timed: Vec<[f64; 7]> = pts.iter().enumerate().map(|(i, p)| [p[0], p[1], p[2], 0.0, 0.0, 0.0, i as f64 * pace.as_secs_f64() * 1e3]).collect();
    params["points"] = json!(timed);
    params["seed"] = json!(seed);
    let pen_up = Instant::now();
    tx.send(Down::Finish)?;
    let mut commit = None;
    // The UI thread's side of the pen-up, as instants: `Final` received, handshake served (with the
    // stamping and request_all it took), `Done` received.
    let (mut final_at, mut served_at, mut done_at) = (None, None, None);
    let (mut serve_stamp, mut serve_ask) = (0.0, 0.0);
    let mut phases = Phases::default();
    let mut serve = |message: Up, g: &mut Gpu<'_>| -> Result<Option<(LiveCommit, Rect)>, Box<dyn std::error::Error>> {
        match message {
            Up::Final(work) => {
                final_at = Some(Instant::now());
                let Some(ui) = ui.as_mut() else { return Err("a CPU stroke has no final work".into()) };
                let (s0, a0) = (ui.t_stamp, ui.t_ask);
                ui.run(g, work, true)?;
                serve_stamp = ui.t_stamp - s0;
                serve_ask = ui.t_ask - a0;
                // Taken before the send: the thread may receive it before `send` returns.
                served_at = Some(Instant::now());
                tx.send(Down::Served(true))?;
                Ok(None)
            }
            Up::Done(result, ph) => {
                done_at = Some(Instant::now());
                phases = ph;
                Ok(Some((*result)?))
            }
            Up::Step(_) => Ok(None),
        }
    };
    let deadline = pen_up + STROKE_COMMIT_WAIT;
    while commit.is_none() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match rx.recv_timeout(left) {
            Ok(m) => commit = serve(m, g)?,
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => return Err("the paint thread stopped".into()),
        }
    }
    // A commit ready within that wait lands in the release frame. Otherwise the frame ends here,
    // showing the live document, and a later one lands the commit.
    let frame_ended = commit.is_none().then(|| ms(pen_up));
    while commit.is_none() {
        let Ok(m) = rx.recv() else { return Err("the paint thread stopped".into()) };
        commit = serve(m, g)?;
    }
    let (commit, overlay) = commit.ok_or("no commit")?;
    let landing_start = Instant::now();
    let (landing, mb, landing_phases) = land(s, commit, params, overlay, (&mut *g.comp, g.device, g.queue, &mut display))?;
    let release = frame_ended.unwrap_or_else(|| ms(pen_up));
    let (tail_per_step, tails) = ui.as_ref().map_or((0.0, 0), |u| (u.tail_saved as f64 / u.tails.max(1) as f64, u.tails));
    if let Some(ui) = ui.as_ref() {
        g.comp.clear_external_mask(ui.layer);
    }
    let _ = worker.join();
    let committed = ms(pen_up);
    let since = |t: Option<Instant>| t.map_or(f64::NAN, |t| t.saturating_duration_since(pen_up).as_secs_f64() * 1e3);
    let span = |a: Option<Instant>, b: Option<Instant>| match (a, b) {
        (Some(a), Some(b)) => b.saturating_duration_since(a).as_secs_f64() * 1e3,
        _ => f64::NAN,
    };
    println!("{landing_phases}");
    println!(
        "pen_up_phases_ms (instants from pen-up) thread_finish_recv={:.2} thread_final_sent={:.2} ui_final_recv={:.2} ui_served={:.2} thread_served_recv={:.2} thread_done_sent={:.2} ui_done_recv={:.2} landing_start={:.2}\n\
         pen_up_phases_ms (durations) finish_dabs={:.2} handshake_wait={:.2} (final sent to UI recv) stamp={serve_stamp:.2} request_all={serve_ask:.2} serve_total={:.2} serve_to_thread={:.2} poll_wait={:.2} feed={:.2} into_commit={:.2} done_gap={:.2} (thread send to UI recv)",
        since(phases.finish_recv),
        since(phases.final_sent),
        since(final_at),
        since(served_at),
        since(phases.served_recv),
        since(phases.done_sent),
        since(done_at),
        landing_start.saturating_duration_since(pen_up).as_secs_f64() * 1e3,
        phases.finish_dabs,
        span(phases.final_sent, final_at),
        span(final_at, served_at),
        span(served_at, phases.served_recv),
        phases.poll_wait,
        phases.feed,
        phases.into_commit,
        span(phases.done_sent, done_at),
    );
    let n = frames.len();
    let total: f64 = frames.iter().sum();
    frames.sort_by(f64::total_cmp);
    let pct = |p: f64| frames[(((n - 1) as f64) * p).round() as usize];
    println!(
        "mode={} frames={n}\n\
         frame_ms mean={:.3} p95={:.3} max={:.3} (stamps+requests {t_work:.1} total, render+wait {t_render:.1} total)\n\
         release_frame_ms={release:.2}\n\
         landing_frame_ms={landing:.2} (uploads {mb:.1} MB)\n\
         pen_up_to_committed_ms={committed:.1}\n\
         tail_tiles_saved_per_step={tail_per_step:.1} (tails stamped {tails})",
        if gpu_dabs { "gpu-live" } else { "cpu-live" },
        total / n as f64,
        pct(0.95),
        pct(1.0),
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map_or("async", String::as_str).to_string();
    let size: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(100.0);
    let hardness: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let dabs: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(4000);
    if !matches!(mode.as_str(), "sync" | "async" | "cpu-live" | "gpu-live") {
        return Err("mode is sync, async, cpu-live or gpu-live".into());
    }
    let smoothing: f64 = args.iter().position(|a| a == "--smoothing").and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let pace_ms: f64 = args.iter().position(|a| a == "--pace-ms").and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(8.0);
    let pace = Duration::try_from_secs_f64(pace_ms / 1e3).map_err(|_| "--pace-ms must be a finite number ≥ 0")?;

    let adapter = pollster::block_on(
        wgpu::Instance::default()
            .request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() }),
    )?;
    // The GPU coverage is R32F where the device blends it (the canvas asks for the same).
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: adapter.features() & wgpu::Features::FLOAT32_BLENDABLE,
        required_limits: adapter.limits(),
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    println!("adapter={:?} backend={:?} type={:?}", info.name, info.backend, info.device_type);
    let mut comp = Compositor::try_new_with_format(&device, Compositor::preferred_acc_format(&adapter))?;

    let mut s = Session::new();
    s.execute("file.new", json!({"width": W, "height": H, "background": "white"}))?;
    s.execute("layer.new.layer", json!({}))?;
    s.edit("texture", |doc, active| {
        let Some(surf) = active.and_then(|id| doc.layer_mut(id)).and_then(|l| l.surface_mut()) else { return Ok(()) };
        let fmt = surf.format();
        for y0 in (0..H).step_by(128) {
            let r = Rect::new(0, y0, W, (y0 + 128).min(H));
            let mut data = Vec::new();
            for y in r.y0..r.y1 {
                for x in r.x0..r.x1 {
                    let v = ((x * 7 + y * 13) % 251) as f32 / 250.0;
                    let g = (x as f32 / W as f32 + (y % 97) as f32 / 400.0).fract();
                    data.extend(photocraft_raster::from_rgba(&fmt, [v, g, ((x ^ y) % 64) as f32 / 63.0, 1.0]));
                }
            }
            surf.write_region(r, &data);
        }
        Ok(())
    })?;

    let mut params = json!({"size": size, "hardness": hardness, "spacing": 0.25, "color": "#ff0000", "smoothing": smoothing / 100.0, "target": "pixels"});
    // The smoothing tail (what ending the stroke adds) exists only with the catch-up at the end.
    if args.iter().any(|a| a == "--catch-up") {
        params["brush"] = json!({"smoothing": {"catchUpOnEnd": true}});
    }
    let (w, h) = (f64::from(W), f64::from(H));
    let step = size * 0.25;
    let margin = size;
    let span = h - 2.0 * margin;
    let segments = ((dabs as f64 * step) / span).ceil().max(1.0) as usize;
    let dx = (w - 2.0 * margin) / segments as f64;
    let mut pts: Vec<[f64; 3]> = vec![[margin, margin, 1.0]];
    let mut pos = (margin, margin);
    'path: for seg in 0..segments {
        let (x0, y0) = pos;
        let (x1, y1) = (margin + (seg + 1) as f64 * dx, if seg % 2 == 0 { h - margin } else { margin });
        let n = (((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt() / step).ceil().max(1.0) as usize;
        for i in 1..=n {
            let f = i as f64 / n as f64;
            pts.push([x0 + (x1 - x0) * f, y0 + (y1 - y0) * f, 1.0]);
            if pts.len() > dabs {
                break 'path;
            }
        }
        pos = (x1, y1);
    }

    if mode.ends_with("-live") {
        let mut g = Gpu { comp: &mut comp, device: &device, queue: &queue };
        return live_run(mode == "gpu-live", &mut g, &mut s, params, &pts, pace);
    }
    // The stroke as the canvas showed it at pen-up: painted, and its live document on the GPU.
    params["points"] = json!([pts[0]]);
    let mut live = LiveStroke::begin_overlay(&s, "paint.stroke", &params)?;
    if !live.is_overlay() {
        return Err("the stroke is not an overlay".into());
    }
    let rest: Vec<StrokePoint> = pts[1..].iter().map(|p| StrokePoint::new(p[0], p[1], p[2] as f32)).collect();
    live.push(&rest)?;
    let mut display = Display { tex: None };
    comp.render(&device, &queue, &live.doc, live.doc.bounds(), |e, o| display.sink(&device, e, o))?;
    wait(&device)?;
    params["points"] = json!(pts);
    params["seed"] = json!(live.seed);
    let overlay = live.overlay_bounds().unwrap_or(Rect::EMPTY);

    let pen_up = Instant::now();
    let (release, landing, mb, landing_phases) = if mode == "sync" {
        let commit = live.into_commit()?;
        let (t, mb, phases) = land(&mut s, commit, params, overlay, (&mut comp, &device, &queue, &mut display))?;
        (ms(pen_up), t, mb, phases)
    } else {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(live.into_commit());
        });
        if let Ok(commit) = rx.recv_timeout(STROKE_COMMIT_WAIT) {
            // Ready in time: the release frame lands it.
            let (t, mb, phases) = land(&mut s, commit?, params, overlay, (&mut comp, &device, &queue, &mut display))?;
            (ms(pen_up), t, mb, phases)
        } else {
            // The release frame ends here, showing the live document: nothing new to draw.
            let release = ms(pen_up);
            let commit = rx.recv()??;
            let (t, mb, phases) = land(&mut s, commit, params, overlay, (&mut comp, &device, &queue, &mut display))?;
            (release, t, mb, phases)
        }
    };
    let committed = ms(pen_up);
    println!("{landing_phases}");
    println!(
        "mode={mode} size={size} hardness={hardness} dabs={dabs}\n\
         release_frame_ms={release:.2}\n\
         landing_frame_ms={landing:.2} (uploads {mb:.1} MB)\n\
         pen_up_to_committed_ms={committed:.1}"
    );
    Ok(())
}
