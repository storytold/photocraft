//! Filter › Camera Raw Filter…: the app's side of the framework's RAW Develop workspace
//! (`craft::imaging::ui::raw_develop`).
//!
//! The workspace keeps the settings, their history, the scope's state and the color samplers; this module gives it the
//! develop. [`PcRawSource`] develops a CPU proxy of the layer (≤ 900 px, `pixel_scale` keeps pixel radii true to the
//! full image) on the runtime's job queue, on the GPU where the settings allow it (`camera_raw_gpu`), and refines the
//! visible part at full resolution. A develop writes its picture and its counts into the source's result slot; the
//! canvas reads the picture, so a landing needs no event and no new source.
//!
//! OK runs `filter.cameraRaw` with the non-default settings, so the result is one history step (or a smart filter on a
//! smart object) and exactly replayable. [`take`] answers the workspace's events and finish.
//!
//! Control channel: `ui.menu.invoke {"id":"filter.cameraRaw","params":{"ui":{"set":{…},
//! "commit":true | "cancel":true}}}`; the reply describes the dialog ([`describe`]). `{"ui":{"saveSettings":true}}`
//! and `{"ui":{"loadSettings":true}}` run Save Settings… / Load Settings… (Camera Raw `.xmp` settings files, see
//! [`photocraft_io::camera_raw_xmp`]) through the file dialog. The settings menu's fields (`syncSettings`,
//! `copySettings`, `pasteSettings`, `resetToOpen`, `resetToDefault`, `applyPrevious`) go in `set`; Open and Done keep
//! the shown raw's settings for Apply Previous Settings. Save Images (`saveImages`, `saveOptions`, `saveImagesSave`,
//! `saveAsJpeg`, …) saves the selected raws through [`save_images`], the engine's `file.rawSaveImages` writer, as a
//! background job.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use craft::behavior::PixelSize;
use craft::host::queue::Cancel;
use craft::imaging::raw::Demosaic as FrameworkDemosaic;
use craft::imaging::scopes::ClippingMask;
use craft::imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopResult, RawDevelopSource, RawDevelopWorkspace, RawFinish, RawPreviewRequest};
use craft::imaging::ui::scopes::{ScopeFrame, ScopeReadout};
use craft::imaging::ui::wide_angle::PreviewDone;
use craft::ui::canvas::{PixelRect, RasterSource};
use craft::ui::dialog::{DialogResult, FullWindowWorkspace, HostedWorkspace, dialog_id};
use craft::ui::primitives::Revision;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::pending::Job;
use egui::ColorImage;
use photocraft_algo::camera_raw::{CameraRaw, DevelopInputs};
use photocraft_algo::histogram::RgbHistogram;
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::camera_raw_gpu::CameraRawGpu;
use crate::dialogs::camera_raw_detail_ui::{DetailPreview, FirstPass, MAX_DEVELOP_PIXELS};
use crate::dialogs::camera_raw_scope_ui as scope_ui;
use crate::dialogs::shared_picture::SharedPicture;

mod convert;
mod filmstrip;
mod menu;
mod open;
pub(crate) mod proxy;
mod save_images;
mod sidecar;

pub use filmstrip::HeldRaw;
pub(crate) use filmstrip::has_unsaved_changes;
pub use menu::menu;
pub use open::{
    REDEVELOP_JOB, RawOpen, Redevelop, on_redevelop_event, open, open_smart_filter, opened_without_dialog, queue_open_dialog, queue_open_dialog_with_file,
    wants_open_dialog, without_develop_note,
};
use open::{Target, non_defaults};
pub(crate) use open::{document_ready, holds_file, holds_open_raw, holds_set, is_developing, keep_place, reviewed_exif, shown_folder, shows_held};
use proxy::{ProxyBase, ProxyJob, Retoned, Toned};
pub(crate) use save_images::RawSave;
pub use save_images::on_save_event;

/// The end of one of RAW Develop's jobs (an open-time re-develop or its final step, a Save Images): handled. `false`
/// for any other job.
pub fn on_job_event(app: &mut PhotocraftApp, e: &photocraft_engine::jobs::JobEvent) -> bool {
    on_redevelop_event(app, e) || on_save_event(app, e)
}
pub use sidecar::sidecar_path;

const PROXY_SIDE: usize = 900;
/// Smallest run of proxy pixels one rayon task takes in the per-pixel passes: below it the
/// split costs more than the work.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const PARALLEL_MIN_PIXELS: usize = 16 * 1024;

/// The hosted workspace this module opens.
pub(crate) type Hosted = HostedWorkspace<RawDevelopWorkspace>;

/// What a develop leaves for the canvas and the readers: its counts, timings and settings. A newer develop replaces it.
pub(crate) struct Developed {
    /// The request's revision.
    pub(crate) revision: u64,
    /// The develop that first asked for these settings: later requests with them (a pan or a zoom)
    /// reuse this frame.
    generation: u64,
    /// The settings it developed.
    pub(crate) settings: CameraRaw,
    /// The developed proxy (straight RGBA).
    pub(crate) processed: Vec<[f32; 4]>,
    /// The developed proxy's histogram.
    pub(crate) after_histogram: RgbHistogram,
    /// Milliseconds of the whole job, of the develop alone and of the histogram.
    pub(crate) render_ms: f64,
    pub(crate) develop_ms: f64,
    pub(crate) histogram_ms: f64,
    /// Where the develop ran: "gpu" or "cpu".
    pub(crate) backend: &'static str,
    /// The scope's counts and clipping mask over the developed pixels: made by the job while a scope
    /// shows, else on the first ask ([`PcRawSource::scope_data`]).
    pub(crate) scope: OnceLock<crate::dialogs::camera_raw_scope_ui::ScopeData>,
}

/// Counts the develop jobs that are queued or running; a job that is dropped unrun counts down too.
struct Running(Arc<AtomicUsize>);

impl Running {
    fn start(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Running(count.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The after picture: the proxy's develop, replaced by the full-resolution refinement where that is ready.
struct AfterRaster {
    picture: Arc<SharedPicture>,
    detail: Arc<Mutex<DetailPreview>>,
    /// The document's display encoding, for the refinement's pixels.
    display: Arc<photocraft_engine::display_color::CanvasDisplay>,
}

impl AfterRaster {
    fn detail(&self) -> MutexGuard<'_, DetailPreview> {
        self.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl RasterSource for AfterRaster {
    fn size(&self) -> PixelSize {
        RasterSource::size(&*self.picture)
    }

    fn revision(&self) -> Revision {
        // The canvas asks every pass: a refinement that landed since is collected here.
        let mut detail = self.detail();
        detail.refresh();
        Revision::of(&(RasterSource::revision(&*self.picture), detail.shown()))
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        // The refinement replaces whole regions without a damage record.
        if self.detail().shown().is_some() { None } else { RasterSource::damage(&*self.picture, since) }
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let detail = self.detail();
        let document = detail.to_document(region);
        if detail.read(document, factor, &self.display, out) {
            return;
        }
        // The proxy, with the parts refined so far over it.
        RasterSource::read(&*self.picture, region, factor, out);
        detail.overlay(document, factor, &self.display, out);
    }
}

/// The before picture: the undeveloped proxy. While it is shown the workspace reads no other picture, so each pass
/// that asks for its revision also collects the refinement and starts the one that waits, as [`AfterRaster`] does.
struct BeforeRaster {
    picture: Arc<SharedPicture>,
    detail: Arc<Mutex<DetailPreview>>,
}

impl RasterSource for BeforeRaster {
    fn size(&self) -> PixelSize {
        RasterSource::size(&*self.picture)
    }

    fn revision(&self) -> Revision {
        // The refinement of the settings the after picture shows is not waiting for the view to return to it.
        self.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner).refresh();
        RasterSource::revision(&*self.picture)
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        RasterSource::damage(&*self.picture, since)
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        RasterSource::read(&*self.picture, region, factor, out);
    }
}

/// What [`PcRawSource::new`] is built from.
pub(crate) struct SourceInit {
    pub(crate) proxy: Vec<[f32; 4]>,
    pub(crate) selection: Option<Vec<f32>>,
    /// Proxy size, the previewed area's size and the side of the blocks the proxy averaged.
    pub(crate) proxy_size: (usize, usize),
    pub(crate) full_size: (usize, usize),
    pub(crate) block: usize,
    pub(crate) float: bool,
    pub(crate) gray: bool,
    pub(crate) display: Arc<photocraft_engine::display_color::CanvasDisplay>,
    pub(crate) gpu: Option<CameraRawGpu>,
    pub(crate) encoding_gamma: f32,
    pub(crate) lab_transform: Arc<craft::cms::Transform>,
    pub(crate) scope_transform: Arc<craft::cms::Transform>,
    pub(crate) detail: DetailPreview,
    pub(crate) ctx: egui::Context,
}

#[cfg(test)]
type BeforePreviewPublish = Arc<dyn Fn(u64, &CameraRaw) + Send + Sync>;

/// PhotoCraft's develop for the RAW Develop workspace: the proxy, the selection coverage, the GPU handle and the
/// result slot the develop jobs fill. Nothing in it is kept across passes beyond those results.
pub(crate) struct PcRawSource {
    /// Proxy pixels (straight RGBA) and size.
    pub(crate) proxy: Arc<Vec<[f32; 4]>>,
    pub(crate) selection: Option<Arc<Vec<f32>>>,
    pub(crate) pw: usize,
    pub(crate) ph: usize,
    /// The previewed area's size, which the pictures cover.
    pub(crate) full_w: usize,
    pub(crate) full_h: usize,
    float: bool,
    gray: bool,
    /// The open-time dialog's camera tone curve: Exposure, white balance and Shadows / Highlights act on the raw data
    /// there, in linear light before this curve, and the preview undoes it to show the same.
    raw_curve: Mutex<Option<Arc<photocraft_io::raw::RawStage>>>,
    display: Arc<photocraft_engine::display_color::CanvasDisplay>,
    pub(crate) gpu: Option<CameraRawGpu>,
    /// Names [`Self::proxy`] for the GPU pass's upload cache.
    source_key: u64,
    /// The develop's inputs besides the settings: the proxy's scale and the document's transfer curve.
    pub(crate) inputs: DevelopInputs,
    pub(crate) lab_transform: Arc<craft::cms::Transform>,
    pub(crate) scope_transform: Arc<craft::cms::Transform>,
    pub(crate) before_histogram: RgbHistogram,
    pub(crate) detail: Arc<Mutex<DetailPreview>>,
    before: BeforeRaster,
    after: AfterRaster,
    /// The last develop's result; the jobs fill it before they return.
    developed: Arc<Mutex<Option<Arc<Developed>>>>,
    /// The develop jobs queued or running, each counted before its request reaches the refinement: the develop at screen
    /// size waits while one may still show its settings' frame. The refinement counts them after
    /// ([`DetailPreview::proxies`]): it does not wait for the job of the request that starts it.
    running: Arc<AtomicUsize>,
    /// Develops started so far: the order of the results.
    issued: AtomicU64,
    /// The settings of the last request, and the order of the develop that first asked for them (the
    /// generation): a request with the same settings (a pan or a zoom) develops nothing new.
    asked: Mutex<Option<CameraRaw>>,
    generation: Arc<AtomicU64>,
    /// The generation whose frame a job makes now, and whether its develop still runs.
    developing: Arc<Mutex<InFlight>>,
    /// The open-time dialog's re-toned proxy, kept across jobs.
    retoned: Arc<Mutex<Option<Retoned>>>,
    /// The CPU develop's proxy before the colour stages, kept across jobs.
    toned: Arc<Mutex<Option<Toned>>>,
    /// Whether the workspace asked for the scope since the last request: the next job then counts it.
    scope_asked: AtomicBool,
    /// Proxy develops run so far, for the tests.
    #[cfg(test)]
    pub(crate) proxy_develops: Arc<AtomicU64>,
    /// Tests can hold one real job after its cancellation check, before the revision guard.
    #[cfg(test)]
    before_preview_publish: Mutex<Option<BeforePreviewPublish>>,
    /// The side of the blocks the proxy averaged: the pictures' reduction.
    block: u32,
    /// Wakes the UI when a refinement lands.
    ctx: egui::Context,
    /// The source at the last screen size: the side of the blocks it averaged, its pixels and the generation the after
    /// picture shows at this size ([`Self::screen_pass`]).
    screen: Arc<Mutex<Option<(usize, ProxyBase, u64)>>>,
}

/// The proxy develop in progress: a request with the same settings waits for its frame, and newer settings wait while its
/// develop runs (one develop at a time).
#[derive(Default)]
pub(crate) struct InFlight {
    /// The generation whose frame a job makes now.
    pub(crate) frame: Option<u64>,
    /// Whether that job's develop still runs.
    pub(crate) develop: bool,
}

impl PcRawSource {
    /// Whether the open-time dialog knows how the raw was developed (its camera tone curve).
    #[cfg(test)]
    pub(crate) fn has_raw_curve(&self) -> bool {
        self.raw_curve.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some()
    }

    /// A source over `init`; its pictures are empty until the first develop lands.
    pub(crate) fn new(init: SourceInit) -> Self {
        let SourceInit {
            proxy,
            selection,
            proxy_size,
            full_size,
            block,
            float,
            gray,
            display,
            gpu,
            encoding_gamma,
            lab_transform,
            scope_transform,
            detail,
            ctx,
        } = init;
        let size = PixelSize::new(full_size.0 as u32, full_size.1 as u32);
        // Before (Y) is the undeveloped proxy, shown through the document's display.
        let picture = SharedPicture::new(size);
        picture.replace(image(&proxy, proxy_size.0, proxy_size.1, &display), block as u32);
        let detail = Arc::new(Mutex::new(detail));
        let before = BeforeRaster { picture, detail: detail.clone() };
        let picture = SharedPicture::new(size);
        let after = AfterRaster { picture, detail: detail.clone(), display: display.clone() };
        PcRawSource {
            before_histogram: RgbHistogram::from_rgba(&proxy),
            proxy: Arc::new(proxy),
            selection: selection.map(Arc::new),
            pw: proxy_size.0,
            ph: proxy_size.1,
            full_w: full_size.0,
            full_h: full_size.1,
            float,
            gray,
            raw_curve: Mutex::new(None),
            display,
            gpu,
            source_key: crate::camera_raw_gpu::source_key(),
            inputs: DevelopInputs { seed: 0, pixel_scale: (proxy_size.0 as f32 / full_size.0.max(1) as f32).min(1.0), encoding_gamma },
            lab_transform,
            scope_transform,
            before,
            after,
            detail,
            developed: Arc::default(),
            running: Arc::default(),
            issued: AtomicU64::new(0),
            asked: Mutex::new(None),
            generation: Arc::default(),
            developing: Arc::default(),
            retoned: Arc::default(),
            toned: Arc::default(),
            scope_asked: AtomicBool::new(false),
            #[cfg(test)]
            proxy_develops: Arc::default(),
            #[cfg(test)]
            before_preview_publish: Mutex::new(None),
            block: block as u32,
            ctx,
            screen: Arc::default(),
        }
    }

    /// Gives the open-time dialog's camera tone curve to the proxy develop and the refinement.
    pub(crate) fn set_raw_curve(&self, curve: Option<Arc<photocraft_io::raw::RawStage>>) {
        self.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner).raw_curve = curve.clone();
        *self.raw_curve.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = curve;
        *self.screen.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        // The same settings develop differently now.
        *self.asked.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// The last develop's result, once one has landed.
    pub(crate) fn developed(&self) -> Option<Arc<Developed>> {
        self.developed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Whether a develop job is queued or running.
    pub(crate) fn pending(&self) -> bool {
        self.running.load(Ordering::Relaxed) > 0
    }

    /// The GPU's or the CPU's name for the last develop.
    pub(crate) fn develop_backend(&self) -> &'static str {
        self.developed().map_or("cpu", |d| d.backend)
    }

    /// What one develop of the proxy reads besides the settings, owned so it runs off the UI thread.
    pub(crate) fn proxy_base(&self) -> ProxyBase {
        ProxyBase {
            proxy: self.proxy.clone(),
            selection: self.selection.clone(),
            raw_curve: self.raw_curve.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone(),
            float: self.float,
            size: (self.pw, self.ph),
            full_w: self.full_w,
            gpu: self.gpu.clone(),
            source_key: self.source_key,
            inputs: self.inputs,
            retoned: self.retoned.clone(),
            toned: self.toned.clone(),
        }
    }

    /// The scope's counts of `developed`, made now when its job did not (no scope showed then).
    pub(crate) fn scope_data<'a>(&self, developed: &'a Developed) -> &'a scope_ui::ScopeData {
        developed.scope.get_or_init(|| {
            scope_ui::ScopeData::new(scope_ui::ScopeInputs {
                revision: developed.revision,
                size: [self.pw, self.ph],
                proxy: &self.proxy,
                developed: &developed.processed,
                selection: self.selection.as_deref().map(Vec::as_slice),
                before_histogram: &self.before_histogram,
                after_histogram: &developed.after_histogram,
                scope_transform: &self.scope_transform,
            })
        })
    }

    /// One develop of the proxy with `settings`.
    fn proxy_job(&self, settings: &CameraRaw) -> ProxyJob {
        ProxyJob { base: self.proxy_base(), params: settings.clone() }
    }

    /// Whether the view shows more pixels than the proxy has, so the visible part is worth refining.
    fn needs_detail(&self, request: &RawPreviewRequest) -> bool {
        request.zoom > self.pw as f64 / self.full_w.max(1) as f64
    }

    /// The develop of the whole picture at the size on screen, shown in place of the proxy until the refinement lands:
    /// the refinement runs it first, or it runs beside a refinement that goes on without it ([`DetailPreview::want`],
    /// which also ends it). Each of its pixels averages a block that is a power of two wide and no coarser than
    /// the screen. `None` where the refinement alone is about as fast: for a small visible part or neutral settings. Also
    /// `None` for an area over the refinement's limit ([`MAX_DEVELOP_PIXELS`]), which this would have to read whole.
    fn screen_pass(&self, request: &RawPreviewRequest, generation: u64, detail: &DetailPreview) -> Option<FirstPass> {
        let mut block = 1usize;
        while (block * 2) as f64 * request.zoom <= 1.0 {
            block *= 2;
        }
        let (w, h) = (self.full_w.div_ceil(block), self.full_h.div_ceil(block));
        let visible = u64::from(request.visible.width().unsigned_abs()) * u64::from(request.visible.height().unsigned_abs());
        let pays = (w as u64 * h as u64).saturating_mul(2) <= visible && !request.settings.is_identity();
        let oversized = (self.full_w as u64).saturating_mul(self.full_h as u64) > MAX_DEVELOP_PIXELS;
        if block == 1 || block >= self.block as usize || !pays || oversized {
            return None;
        }
        let (source, area, coverage) = detail.input();
        let (base, screen, settings) = (self.proxy_base(), self.screen.clone(), request.settings.clone());
        let (running, developed, picture) = (self.running.clone(), self.developed.clone(), self.after.picture.clone());
        let (display, gray, ctx) = (self.display.clone(), self.gray, self.ctx.clone());
        let latest = self.generation.clone();
        Some(Box::new(move |stopped| {
            // Newer settings end this pass even before the refinement hears of them.
            let stop = || stopped() || latest.load(Ordering::Relaxed) != generation;
            let stop: &dyn Fn() -> bool = &stop;
            let current = |slot: &Option<Arc<Developed>>| slot.as_ref().is_some_and(|d| d.generation == generation);
            let slot = || developed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // The proxy of these settings shows first.
            loop {
                let idle = running.load(Ordering::Relaxed) == 0;
                if current(&slot()) {
                    break;
                }
                if idle || stop() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            if stop() {
                return;
            }
            let base = {
                let mut kept = screen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if kept.as_ref().is_none_or(|(b, ..)| *b != block) {
                    let selection = match base.selection {
                        Some(_) => {
                            let Some(samples) = convert::box_coverage_until(&coverage, area, block, stop) else { return };
                            Some(Arc::new(samples))
                        }
                        None => None,
                    };
                    let Some(proxy) = convert::box_average_until(&source, area, block, stop) else { return };
                    let proxy = Arc::new(proxy);
                    let source_key = crate::camera_raw_gpu::source_key();
                    let gpu = base.gpu.as_ref().map(CameraRawGpu::for_screen);
                    // Its own caches: the preview's kept pictures belong to the proxy's pixels and are not replaced by this
                    // develop's, nor this one's by the preview's.
                    let (retoned, toned) = (Arc::default(), Arc::default());
                    *kept = Some((block, ProxyBase { proxy, selection, size: (w, h), source_key, retoned, toned, gpu, ..base }, 0));
                }
                match kept.as_ref() {
                    Some((_, base, shown)) if *shown != generation => base.clone(),
                    _ => return,
                }
            };
            if stop() {
                return;
            }
            // The GPU's develop runs to its end: a frame no longer wanted is not converted.
            let Some(mut frame) = ProxyJob { base, params: settings }.run_until(stop).filter(|_| !stop()) else { return };
            if gray {
                to_gray(&mut frame.px);
            }
            let image = proxy::display_pixels(&frame.px, w, h, &display);
            let slot = slot();
            if current(&slot) && !stop() {
                picture.replace(image, block as u32);
                if let Some((_, _, shown)) = screen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut() {
                    *shown = generation;
                }
                ctx.request_repaint();
            }
        }))
    }
}

impl PcRawSource {
    /// The work of the develop job for `request`, which the job runs with its cancellation.
    pub(crate) fn preview(&self, request: &RawPreviewRequest) -> impl FnOnce(&Cancel) -> Result<PreviewDone, String> + Send + use<> {
        // The request's revision only counts source changes; the develops of one source are told apart by this order, so
        // an older job that finishes after a newer one does not replace its result, and the refinement follows the
        // settings.
        let order = self.issued.fetch_add(1, Ordering::Relaxed) + 1;
        // The workspace asks for every pan and zoom too; only new settings start a new generation.
        let generation = {
            let mut asked = self.asked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if asked.as_ref() != Some(&request.settings) {
                *asked = Some(request.settings.clone());
                self.generation.store(order, Ordering::Relaxed);
            }
            self.generation.load(Ordering::Relaxed)
        };
        // Counted before the refinement starts, whose develop at screen size waits for this job's frame.
        let running = Running::start(&self.running);
        let proxy_running = {
            let mut detail = self.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // New settings, whether or not the view needs a refinement: a later zoom does not count as a change.
            if generation == order {
                detail.changed = web_time::Instant::now();
            }
            if self.needs_detail(request) {
                let visible = detail.to_document(request.visible);
                detail.first = self.screen_pass(request, generation, &detail);
                detail.want(&self.ctx, order, &request.settings, &self.inputs, visible);
            } else {
                detail.unwant();
            }
            // Counted after: a zoom or a pan with rested settings refines at once, and later refinements wait for this job.
            Running::start(&detail.proxies)
        };
        let wants_scope = self.scope_asked.swap(false, Ordering::Relaxed);
        let job = self.proxy_job(&request.settings);
        let gray = self.gray;
        let settings = request.settings.clone();
        let picture = self.after.picture.clone();
        let developed = self.developed.clone();
        let generations = self.generation.clone();
        let developing = self.developing.clone();
        let proxy = self.proxy.clone();
        let selection = self.selection.clone();
        let scope_transform = self.scope_transform.clone();
        let before_histogram = self.before_histogram.clone();
        let display = self.display.clone();
        let (pw, ph) = (self.pw, self.ph);
        let block = self.block;
        #[cfg(test)]
        let proxy_develops = self.proxy_develops.clone();
        #[cfg(test)]
        let before_preview_publish = self.before_preview_publish.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        move |cancel: &Cancel| {
            let _running = (running, proxy_running);
            let done = |developed: &Developed| {
                let label = if developed.backend == "gpu" { "GPU" } else { "CPU" };
                PreviewDone::new(Duration::from_secs_f64(developed.render_ms.max(0.0) / 1000.0)).backend(label)
            };
            // The frame of these settings is shown, or a job develops it now: a pan or a zoom develops nothing. One develop
            // runs at a time: newer settings wait for the running one, and a waiting job whose settings were replaced
            // meanwhile gives up, so a slider drag leaves at most one develop waiting, with the newest settings.
            loop {
                // The shown frame is read while holding the claim: a job that publishes does so before it lets the
                // claim go, so a frame of these settings is seen here or the claim is still theirs.
                let mut now = developing.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(shown) = developed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().filter(|d| d.generation == generation) {
                    return Ok(done(shown));
                }
                // Newer settings were asked for since: this frame would not be shown, so it neither takes the claim
                // from their job nor develops. A pan cancels without changing the settings, so it still runs.
                if generations.load(Ordering::Relaxed) != generation {
                    return Err("RAW Develop preview cancelled".to_string());
                }
                // The web runs one job at a time: nothing to wait for there.
                if (now.frame != Some(generation) && !now.develop) || cfg!(target_arch = "wasm32") {
                    *now = InFlight { frame: Some(generation), develop: true };
                    break;
                }
                drop(now);
                if cancel.is_cancelled() || generations.load(Ordering::Relaxed) != generation {
                    return Err("RAW Develop preview cancelled".to_string());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            /// Marks the develop of generation `.1` ended when dropped, however it ends; with `.2` also its frame (the job ended).
            struct Developing(Arc<Mutex<InFlight>>, u64, bool);
            impl Drop for Developing {
                fn drop(&mut self) {
                    let mut now = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    if now.frame == Some(self.1) {
                        if self.2 {
                            now.frame = None;
                        }
                        now.develop = false;
                    }
                }
            }
            let _making_frame = Developing(developing.clone(), generation, true);
            let running_develop = Developing(developing, generation, false);
            #[cfg(test)]
            proxy_develops.fetch_add(1, Ordering::Relaxed);
            // A pan or a zoom cancels the job, but its settings are still the ones to show; cancelled with newer settings
            // asked for, the develop stops at its next stage and shows nothing.
            let stale = || cancel.is_cancelled() && generations.load(Ordering::Relaxed) != generation;
            let frame = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run_until(&stale))).map_err(|_| "RAW Develop preview failed".to_string());
            // Newer settings may develop while this frame is published.
            drop(running_develop);
            let frame = frame?;
            let Some(mut frame) = frame.filter(|_| !stale()) else {
                return Err("RAW Develop preview cancelled".to_string());
            };
            let label = if frame.backend == "gpu" { "GPU" } else { "CPU" };
            let superseded = |slot: &Option<Arc<Developed>>| slot.as_ref().is_some_and(|current| current.revision > order);
            // A newer develop is shown already: this frame is neither counted nor converted.
            if superseded(&developed.lock().unwrap_or_else(std::sync::PoisonError::into_inner)) {
                return Ok(PreviewDone::new(Duration::from_secs_f64(frame.ms.max(0.0) / 1000.0)).backend(label));
            }
            // The full-resolution develop writes back through the source format. Apply the same
            // conversion to the RGBA proxy before its histogram and display, even for colour edits.
            if gray {
                to_gray(&mut frame.px);
            }
            let histogram_start = crate::gpu_canvas::now_ms();
            let after_histogram = RgbHistogram::from_rgba(&frame.px);
            let histogram_ms = crate::gpu_canvas::now_ms() - histogram_start;
            let image = proxy::display_pixels(&frame.px, pw, ph, &display);
            let scope = OnceLock::new();
            if wants_scope {
                let _ = scope.set(scope_ui::ScopeData::new(scope_ui::ScopeInputs {
                    revision: order,
                    size: [pw, ph],
                    proxy: &proxy,
                    developed: &frame.px,
                    selection: selection.as_deref().map(Vec::as_slice),
                    before_histogram: &before_histogram,
                    after_histogram: &after_histogram,
                    scope_transform: &scope_transform,
                }));
            }
            let render_ms = frame.ms + (crate::gpu_canvas::now_ms() - histogram_start);
            let result = Developed {
                revision: order,
                generation,
                settings,
                processed: frame.px,
                after_histogram,
                render_ms,
                develop_ms: frame.develop_ms,
                histogram_ms,
                backend: frame.backend,
                scope,
            };
            #[cfg(test)]
            if let Some(before_publish) = before_preview_publish {
                before_publish(order, &result.settings);
            }
            let timing = done(&result);
            // A job for older settings that finishes after a newer one must not replace its result.
            let mut slot = developed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // Cancelled with newer settings asked for while its frame was converted: it is not shown either.
            if stale() {
                return Err("RAW Develop preview cancelled".to_string());
            }
            if !superseded(&slot) {
                picture.replace(image, block);
                *slot = Some(Arc::new(result));
            }
            Ok(timing)
        }
    }

    /// `at`, a point in the previewed area's pixels (the workspace's image pixels: its hover and sampler points), as
    /// fractions of that area, which the proxy pictures cover.
    fn fraction(&self, at: [f64; 2]) -> [f64; 2] {
        [at[0] / self.full_w.max(1) as f64, at[1] / self.full_h.max(1) as f64]
    }
}

impl RawDevelopSource for PcRawSource {
    fn after(&self) -> &dyn RasterSource {
        &self.after
    }

    fn before(&self) -> &dyn RasterSource {
        &self.before
    }

    fn develop(&self, request: &RawPreviewRequest) -> Job<PreviewDone, String> {
        let preview = self.preview(request);
        Job::new(move |_progress, cancel| preview(cancel))
    }

    fn auto(&self, settings: &CameraRaw) -> CameraRaw {
        let mut next = settings.clone();
        photocraft_algo::camera_raw::auto_tone(&self.proxy, &mut next);
        next
    }

    fn scope(&self, before: bool, region: bool, at: Option<[f64; 2]>, show: &mut dyn FnMut(Option<ScopeFrame<'_>>)) {
        self.scope_asked.store(true, Ordering::Relaxed);
        let Some(developed) = self.developed() else {
            show(None);
            return;
        };
        let pixels: &[[f32; 4]] = if before { &self.proxy } else { &developed.processed };
        let hover = at
            .and_then(|at| scope_ui::pixel_at(self.fraction(at), [self.pw, self.ph], pixels, |_| None))
            .and_then(|pixel| scope_ui::hover_target(pixel, &self.scope_transform));
        self.scope_data(&developed).show(before, region, hover, show);
    }

    fn clipping(&self) -> Option<(Arc<ClippingMask>, Revision)> {
        self.scope_asked.store(true, Ordering::Relaxed);
        self.developed().map(|developed| self.scope_data(&developed).clipping())
    }

    fn sample(&self, at: [f64; 2], before: bool, lab: bool) -> Option<ScopeReadout> {
        let developed = self.developed()?;
        let pixels: &[[f32; 4]] = if before { &self.proxy } else { &developed.processed };
        let pixel = scope_ui::pixel_at(self.fraction(at), [self.pw, self.ph], pixels, |_| None)?;
        Some(scope_ui::readout(pixel, lab, &self.lab_transform))
    }

    fn has_selection(&self) -> bool {
        self.selection.is_some()
    }
}

/// Gives each pixel the gray a Grayscale source stores.
fn to_gray(px: &mut [[f32; 4]]) {
    for pixel in px {
        let level = photocraft_color::convert::rgb_to_gray([pixel[0], pixel[1], pixel[2]]);
        pixel[..3].fill(level);
    }
}

/// App state beside the hosted workspace while RAW Develop is open.
pub(crate) struct RawSession {
    /// The document the preview was made from: a filter's OK writes only there.
    pub(crate) document: photocraft_doc::DocId,
    /// The layer the filter applies to.
    pub(crate) layer: LayerId,
    pub(crate) target: Target,
    /// Set for the open-time dialog ([`Target::OpenRaw`]).
    pub(crate) raw_open: Option<RawOpen>,
    /// How many tiles the open-time dialog got: the first places of the shelf. A raw that opened later has none and
    /// waits for the next dialog.
    pub(crate) tiles: usize,
    /// Settings when the dialog opened (stored settings of an edited smart filter): what OK validates against.
    pub(crate) original: CameraRaw,
    /// The develop the workspace reads.
    pub(crate) source: Arc<PcRawSource>,
    /// The GPU develop, when the app may use one; the tests read it to check the pass.
    #[cfg(test)]
    pub(crate) gpu: Option<CameraRawGpu>,
}

/// The hosted workspace, while it is open.
pub(crate) fn hosted(app: &PhotocraftApp) -> Option<&Hosted> {
    app.framework.dialogs.get::<Hosted>()
}

/// The hosted workspace, for the app's answers to its events.
pub(crate) fn hosted_mut(app: &mut PhotocraftApp) -> Option<&mut Hosted> {
    app.framework.dialogs.get_mut::<Hosted>()
}

/// The settings the workspace holds now: the one copy while it is open.
pub(crate) fn settings(app: &PhotocraftApp) -> Option<&CameraRaw> {
    hosted(app).map(|h| h.workspace().session())
}

/// The demosaic the workspace shows for the raw being opened.
pub(crate) fn workspace_demosaic(hosted: &Hosted) -> Option<photocraft_io::raw::Demosaic> {
    let fields = hosted.workspace().json_fields(&**hosted.source())?;
    let value = fields.get("demosaic")?.clone();
    serde_json::from_value::<FrameworkDemosaic>(value).ok().map(from_framework)
}

/// The framework's demosaic for the app's.
pub(crate) fn to_framework(d: photocraft_io::raw::Demosaic) -> FrameworkDemosaic {
    use photocraft_io::raw::Demosaic;
    match d {
        Demosaic::Ahd => FrameworkDemosaic::Ahd,
        Demosaic::Mhc => FrameworkDemosaic::Mhc,
        Demosaic::Bilinear => FrameworkDemosaic::Bilinear,
    }
}

/// The app's demosaic for the framework's.
pub(crate) fn from_framework(d: FrameworkDemosaic) -> photocraft_io::raw::Demosaic {
    use photocraft_io::raw::Demosaic;
    match d {
        FrameworkDemosaic::Mhc => Demosaic::Mhc,
        FrameworkDemosaic::Bilinear => Demosaic::Bilinear,
        _ => Demosaic::Ahd,
    }
}

/// Params for the engine: only the settings that differ from the defaults.
pub(crate) fn command_params(settings: &CameraRaw) -> Value {
    non_defaults(settings)
}

/// `px` (`w`×`h`) as a display image. Bands are copied straight from `px` and converted in parallel (#4682), not a
/// whole copy of the proxy converted on one thread.
pub(crate) fn image(px: &[[f32; 4]], w: usize, h: usize, display: &photocraft_engine::display_color::CanvasDisplay) -> ColorImage {
    crate::dialogs::camera_raw_detail_ui::display_image(Rect::new(0, 0, w as i32, h as i32), display, |r, out| {
        let start = (r.y0.max(0) as usize).saturating_mul(w);
        if let Some(src) = px.get(start..start.saturating_add(out.len())) {
            out.copy_from_slice(src);
        }
    })
}

/// The reply that describes RAW Develop: its settings and what the develop and the scope hold. `null` while it is
/// closed.
pub(crate) fn describe(app: &PhotocraftApp) -> Value {
    let (Some(session), Some(hosted)) = (app.raw.as_ref(), hosted(app)) else { return Value::Null };
    let source = &session.source;
    let developed = source.developed();
    let fields = hosted.workspace().json_fields(&**hosted.source()).unwrap_or(Value::Null);
    let before = fields.get("before").and_then(Value::as_bool).unwrap_or(false);
    let scope = fields.get("scope").cloned().unwrap_or(Value::Null);
    let region = scope.get("selectedRegion").and_then(Value::as_bool).unwrap_or(false);
    let h = if before { Some(&source.before_histogram) } else { developed.as_ref().map(|d| &d.after_histogram) };
    let histogram = h.map(|h| {
        json!({"source": if before { "before" } else { "after" }, "approximate": true, "size": [source.pw, source.ph],
            "sampleDomain": "preview-rgb", "range": [0, 1], "red": h.channels[0].as_slice(), "green": h.channels[1].as_slice(), "blue": h.channels[2].as_slice(),
            "samples": h.samples, "transparent": h.transparent, "invalid": h.invalid, "underflow": h.underflow, "overflow": h.overflow, "shadows": h.shadows,
            "highlights": h.highlights})
    });
    let mut detail = source.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    detail.refresh();
    let mut result = json!({
        "layer": session.layer.0,
        "params": serde_json::to_value(hosted.workspace().session()).unwrap_or(Value::Null),
        "proxy": [source.pw, source.ph],
        "renderMs": developed.as_ref().map_or(0.0, |d| d.render_ms),
        "developMs": developed.as_ref().map_or(0.0, |d| d.develop_ms),
        "developBackend": source.develop_backend(),
        "histogramMs": developed.as_ref().map_or(0.0, |d| d.histogram_ms),
        "previewRevision": developed.as_ref().map_or(0, |d| d.revision),
        "histogram": histogram,
        "smartFilter": match session.target {
            Target::SmartFilter(index) => Some(index),
            Target::NewFilter(_) | Target::OpenRaw => None,
        },
        "openingRaw": session.raw_open.as_ref().map(|r| json!({"name": r.name, "path": r.path, "demosaic": workspace_demosaic(hosted).unwrap_or(r.demosaic).id()})),
        "sourceSize": [source.full_w, source.full_h],
        "previewPending": source.pending(),
        "previewApproximate": !detail.ready && (source.pw != source.full_w || source.ph != source.full_h),
        "detailPending": detail.pending(),
        "detailError": detail.error,
        "scope": scope,
        "hasScopeSelection": source.selection.is_some(),
    });
    drop(detail);
    // The vectorscope's counts for the Before/region pair; the workspace's own fields carry the pointer readout and the samplers' readouts.
    result["vectorscope"] = developed.as_ref().map_or(Value::Null, |d| scope_ui::vectorscope_reply(source.scope_data(d), before, region));
    if let (Value::Object(out), Value::Object(own)) = (&mut result, fields) {
        for (key, value) in own {
            out.entry(key).or_insert(value);
        }
    }
    if let Value::Object(out) = &mut result {
        out.entry("pointerReadout").or_insert(Value::Null);
        out.entry("samplerReadouts").or_insert(json!([]));
    }
    result
}

/// Show Image Processor's sole temporary first raw through the ordinary import workspace. Its document stays among the
/// open ones: Image Processor owns it and closes it.
pub(crate) fn open_processor_raw(app: &mut PhotocraftApp, document: photocraft_doc::DocId, name: &str, path: &str, warnings: &[String]) -> Result<(), String> {
    open::hold_raw(app, document, None, name, Some(path), (None, None), warnings);
    filmstrip::open_held(app, &app.ctx().clone(), 0)
}

/// The result pump (a `TAKERS` row): answers the workspace's events, files a held OK, and ends a cancelled session.
/// Each call acts on what the workspace reported since the last call, whatever number of passes the frame ran: the host keeps
/// every pass's events and a held OK is taken once. A finish or cancel leaves its reply for the menu request that
/// caused it (`app.raw_reply`).
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some(reply) = take_with(app, ctx) {
        app.raw_reply = Some(reply);
    }
}

/// [`take`], with the reply of a finish that landed in this call: the command's result, an error, or `{"cancelled": true}`.
pub(crate) fn take_with(app: &mut PhotocraftApp, ctx: &egui::Context) -> Option<Result<Value, String>> {
    // A raw queued by an open (`queue_open_dialog`) shows its dialog on the next pass; the shelf keeps it as the
    // filmstrip's tile while it is shown. The workspace can't add a tile once it is open, so it waits for raws
    // still opening in the background: raws opened together share one filmstrip (#23540).
    if app.raw.is_none()
        && !app.raw_shelf.is_empty()
        && !raw_still_opening(app)
        && let Err(e) = filmstrip::open_held(app, ctx, 0)
    {
        // The raw opens without the dialog, developed with the defaults.
        open::open_unshown(app);
        app.ui.status = e;
        app.ui.status_error = true;
    }
    let events = hosted_mut(app).map(Hosted::take_events).unwrap_or_default();
    for event in events {
        let outcome = match event {
            RawDevelopEvent::Show(index) => filmstrip::show_raw(app, ctx, index).map(|()| Value::Null),
            RawDevelopEvent::Item { index, settings, demosaic, .. } => {
                filmstrip::take_item(app, index, *settings, demosaic, true);
                continue;
            }
            RawDevelopEvent::SaveSettings => sidecar::save_settings(app),
            RawDevelopEvent::LoadSettings => sidecar::load_settings(app),
            RawDevelopEvent::SaveImages { raws, options, .. } => save_images::start(app, &raws, *options).map(|_| Value::Null),
            RawDevelopEvent::ChooseSaveFolder => app.ask_folder(|app, folder| {
                if let Some(hosted) = hosted_mut(app) {
                    hosted.workspace_mut().set_save_folder(folder);
                }
                Ok(Value::Null)
            }),
            RawDevelopEvent::StopSaving => {
                save_images::stop(app);
                continue;
            }
            // The develop is keyed by the settings, so an edit needs no answer here.
            _ => continue,
        };
        sidecar::report_file_error(app, outcome);
    }
    let mut reply = None;
    // PLAN: raws opened after the workspace opened are not in its filmstrip: the workspace has no call to add a tile
    // (owner: dialogs-w17).
    if app.raw.as_ref().is_some_and(|s| s.target == Target::OpenRaw) {
        filmstrip::read_thumb_stages(app, ctx);
        filmstrip::sync_pictures(app, ctx);
        save_images::sync_progress(app);
    }
    if let Some(result) = hosted_mut(app).and_then(Hosted::take_ok) {
        let outcome = crate::dialogs::image_processor_ui::first_raw::finish(app, &result).unwrap_or_else(|| finish(app, &result));
        if let Some(hosted) = hosted_mut(app) {
            hosted.answer_ok(outcome.as_ref().map(|_| ()).map_err(|e| Label::from(e.clone())));
        }
        reply = Some(outcome);
    }
    match app.framework.dialogs.take::<Hosted>() {
        Some(DialogResult::Cancel) => {
            crate::dialogs::image_processor_ui::first_raw::cancel(app);
            open::cancel(app);
            reply.get_or_insert(Ok(json!({"cancelled": true})));
        }
        // The held OK was answered and the app acted on it.
        Some(_) => app.raw = None,
        None => {}
    }
    // Whatever the dialog opened or closed moved the focus: a set of files picked together gets its last pick back.
    crate::jobs_ui::settle_raw_batches(app);
    reply
}

/// Whether a background open that will queue a raw is still running or waits for a free job: a raw path, or a pathless
/// raw whose bytes `jobs_ui::start_open` kept.
fn raw_still_opening(app: &PhotocraftApp) -> bool {
    let raw_path = |path: &str| {
        std::path::Path::new(path).extension().is_some_and(|ext| photocraft_io::raw::EXTENSIONS.contains(&ext.to_string_lossy().to_ascii_lowercase().as_str()))
    };
    app.jobs.opens.iter().any(|o| app.jobs.open_bytes.contains_key(&o.job) || o.path.as_deref().is_some_and(raw_path))
        || app.jobs.pending_opens.iter().any(|o| raw_path(&o.path))
}

/// Holds a request to quit while a raw being opened has changes that quitting would lose, and says so in both windows:
/// this one lies in front of the main window.
pub(crate) fn holds_quit(app: &mut PhotocraftApp) -> bool {
    if !has_unsaved_changes(app) {
        return false;
    }
    let message = tl!("RAW Develop has unsaved changes. Choose Done, Open or Cancel there before you quit.").to_string();
    let ctx = app.ctx().clone();
    if let Some(hosted) = hosted_mut(app) {
        hosted.workspace_mut().status(Some(Label::from(message.clone())));
        craft::ui::runtime::access::announce(&ctx, message.clone(), craft::ui::runtime::access::Politeness::Assertive);
    }
    app.ui.status = message;
    app.ui.status_error = true;
    true
}

/// Closes RAW Develop without acting on it: a request that opened it and was then refused.
pub(crate) fn dismiss(app: &mut PhotocraftApp, ctx: &egui::Context) {
    app.framework.dialogs.cancel_by_id(ctx, dialog_id(RawDevelopWorkspace::KEY));
    let _ = app.framework.dialogs.take::<Hosted>();
    app.raw = None;
}

/// OK of the workspace: the command (or the open) its target asks for. A failure leaves the session as it is, so the
/// workspace stays open with its settings.
fn finish(app: &mut PhotocraftApp, result: &RawDevelopResult) -> Result<Value, String> {
    if app.raw.as_ref().is_some_and(|session| session.target == Target::OpenRaw) {
        filmstrip::sync_marks(app);
    }
    let session = app.raw.as_ref().ok_or(tl!("RAW Develop isn't open"))?;
    // A file that finished opening behind the workspace can be the active document now. The open-time dialog
    // is not bound: its filmstrip switches the active document itself.
    if session.target != Target::OpenRaw && app.session.active().is_none_or(|st| st.doc.id != session.document) {
        return Err(tl!("RAW Develop belongs to a different document").to_string());
    }
    let (layer, target, original) = (session.layer, session.target.clone(), session.original.clone());
    let raw = session.raw_open.clone();
    let settings = &result.settings;
    let reply = match (result.finish, target) {
        (RawFinish::Open | RawFinish::Done, Target::OpenRaw) => {
            let mut raw = raw.ok_or("no raw file is being opened")?;
            if let Some(demosaic) = result.demosaic {
                raw.demosaic = from_framework(demosaic);
            }
            filmstrip::keep(app, settings, raw.demosaic, false);
            // An edit of this request may have changed other selected raws after the last pass reported them.
            filmstrip::take_workspace_items(app);
            // Apply Previous Settings, in this window and the next, gives a raw the settings of the raw
            // shown at a Done, or at an Open once that raw has opened (`open_all`).
            if result.finish == RawFinish::Done {
                let reply = filmstrip::done(app, settings, &raw, &original);
                // Keep the workspace and every raw open when Done cannot save the edits.
                if reply.get("done").and_then(Value::as_bool) == Some(false) {
                    return Err(app.ui.status.clone());
                }
                RawDevelopWorkspace::remember_previous(app.ctx(), settings);
                reply
            } else {
                let tiles = hosted(app).map_or(0, |h| h.workspace().filmstrip().len());
                filmstrip::open_all(app, settings, &raw, &original, (&result.selected, tiles))?
            }
        }
        (_, Target::NewFilter(destination)) => {
            let mut p = command_params(settings);
            p["target"] = destination;
            p["layer"] = json!(layer.0);
            app.run("filter.cameraRaw", p)?
        }
        (_, Target::SmartFilter(index)) => {
            settings.validate_changes(&original)?;
            // Every setting, not just the non-defaults: setParams merges into the stored ones, so a control reset to its
            // default must overwrite the old value.
            let params = serde_json::to_value(settings).map_err(|e| e.to_string())?;
            app.run("layer.smartFilter.setParams", json!({"layer": layer.0, "index": index, "params": params}))?
        }
        (_, Target::OpenRaw) => return Err("Ok is for filters; a raw being opened finishes with Open or Done".into()),
    };
    app.raw = None;
    Ok(reply)
}

/// `CameraRaw` with the named fields set (the type is `#[non_exhaustive]`, so no struct expression), or a copy of a base with them set.
#[cfg(test)]
macro_rules! cr {
    ($($f:ident : $v:expr),* $(,)?) => {{
        let mut s = CameraRaw::default();
        $(s.$f = $v;)*
        s
    }};
    ($base:expr => $($f:ident : $v:expr),* $(,)?) => {{
        let mut s: CameraRaw = $base;
        $(s.$f = $v;)*
        s
    }};
}

/// Raws removed from the tab list until Open. A raw still in the session already counts as a document.
pub(crate) fn held_tab_count(app: &PhotocraftApp) -> usize {
    app.raw_shelf.iter().filter(|held| held.raw.developed.is_some()).count()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod identity_tests;

#[cfg(test)]
mod visible_part_tests;

#[cfg(test)]
mod retone_cache_tests;

#[cfg(test)]
mod cancel_tests;

#[cfg(test)]
mod filmstrip_order_tests;

#[cfg(test)]
mod selection_tests;

#[cfg(test)]
mod quit_tests;

#[cfg(test)]
mod sync_tests;

#[cfg(test)]
mod apply_previous_tests;

#[cfg(test)]
mod save_images_tests;

#[cfg(test)]
mod global_default_tests;

#[cfg(test)]
mod selection_area_tests {
    use super::*;

    const W: i32 = 800;
    const H: i32 = 600;
    const SX: i32 = 300;
    const SY: i32 = 260;
    const SW: i32 = 300;
    const SH: i32 = 140;

    fn grey_app() -> (Box<PhotocraftApp>, egui::Context) {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let ctx = app.ctx().clone();
        app.run("file.new", json!({"width": W, "height": H, "background": "white"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#808080"})).unwrap();
        (app, ctx)
    }

    fn settle_preview(app: &mut PhotocraftApp, previous_revision: u64) -> u64 {
        crate::canvas::testing::frame(app);
        for _ in 0..2000 {
            crate::canvas::testing::frame(app);
            craft::ui::runtime::pending::finish_jobs(app.ctx(), Duration::from_secs(30));
            crate::canvas::testing::frame(app);
            let state = describe(app);
            let revision = state["previewRevision"].as_u64().unwrap_or(0);
            if revision > previous_revision && state["previewPending"] == false && !state["histogram"].is_null() {
                return revision;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("RAW Develop preview did not settle past revision {previous_revision}: {}", describe(app));
    }

    #[test]
    fn preview_on_selected_pixel_layer_centres_vignette_on_selection_and_matches_commit() {
        let (mut app, ctx) = grey_app();
        app.run("select.rect", json!({"x": SX, "y": SY, "width": SW, "height": SH})).unwrap();
        open(&mut app, &ctx).unwrap();
        let initial_rev = settle_preview(&mut app, 0);

        let info = describe(&app);
        assert_eq!(info["sourceSize"], json!([SW, SH]), "preview picture size is the selection rectangle");

        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"vignetteAmount": -100}}})).unwrap().unwrap();
        settle_preview(&mut app, initial_rev);

        let source = app.raw.as_ref().unwrap().source.clone();
        let developed = source.developed().unwrap();
        let (pw, ph) = (source.pw, source.ph);
        assert_eq!((pw, ph), (SW as usize, SH as usize), "300×140 selection fits 1:1 in the proxy");

        let preview_tl = developed.processed[0][0];
        let preview_mid = developed.processed[(ph / 2) * pw + (pw / 2)][0];
        let preview_br = developed.processed[(ph - 1) * pw + (pw - 1)][0];
        assert!(preview_tl < 0.15, "preview top-left corner darkens strongly: {preview_tl}");
        assert!(preview_br < 0.15, "preview bottom-right corner darkens strongly: {preview_br}");
        assert!((preview_mid - 0.5).abs() < 0.02, "preview middle stays unchanged: {preview_mid}");

        // Commit via OK and compare the preview pixels with the committed layer pixels.
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
        let st = app.session.active().unwrap();
        let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        for &(dx, dy) in &[(0usize, 0usize), (pw / 2, ph / 2), (pw - 1, ph - 1), (pw / 4, ph / 4)] {
            let preview_px = developed.processed[dy * pw + dx][0];
            let committed_px = surf.rgba(SX + dx as i32, SY + dy as i32)[0];
            assert!((preview_px - committed_px).abs() < 0.02, "preview vs commit mismatch at selection offset ({dx}, {dy}): {preview_px} vs {committed_px}");
        }
    }

    #[test]
    fn preview_on_feathered_selection_matches_commit() {
        let (mut app, ctx) = grey_app();
        app.run("select.rect", json!({"x": SX, "y": SY, "width": SW, "height": SH, "feather": 12})).unwrap();
        let bounds = app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
        open(&mut app, &ctx).unwrap();
        let initial_rev = settle_preview(&mut app, 0);

        assert_eq!(describe(&app)["sourceSize"], json!([bounds.width(), bounds.height()]));
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"vignetteAmount": -100}}})).unwrap().unwrap();
        settle_preview(&mut app, initial_rev);

        let source = app.raw.as_ref().unwrap().source.clone();
        let developed = source.developed().unwrap();
        let (pw, ph) = (source.pw, source.ph);
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
        let st = app.session.active().unwrap();
        let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        for &(dx, dy) in &[(0usize, 0usize), (16, 16), (pw / 2, ph / 2), (pw - 16, ph - 16)] {
            let preview_px = developed.processed[dy * pw + dx][0];
            let committed_px = surf.rgba(bounds.x0 + dx as i32, bounds.y0 + dy as i32)[0];
            assert!((preview_px - committed_px).abs() < 0.02, "feathered preview vs commit mismatch at ({dx}, {dy}): {preview_px} vs {committed_px}");
        }
    }

    #[test]
    fn preview_on_smart_object_with_selection_keeps_whole_picture_and_matches_commit() {
        let (mut app, ctx) = grey_app();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("select.rect", json!({"x": SX, "y": SY, "width": SW, "height": SH})).unwrap();
        open(&mut app, &ctx).unwrap();
        let initial_rev = settle_preview(&mut app, 0);

        assert_eq!(describe(&app)["sourceSize"], json!([W, H]), "smart object preview keeps the whole picture");
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"vignetteAmount": -100}}})).unwrap().unwrap();
        settle_preview(&mut app, initial_rev);

        let source = app.raw.as_ref().unwrap().source.clone();
        let developed = source.developed().unwrap();
        let (pw, ph) = (source.pw, source.ph);
        assert_eq!((pw, ph), (W as usize, H as usize));
        // Selection upper-left (300, 260) is near the canvas centre, so it stays bright on a Smart Object.
        let preview_sel_tl = developed.processed[SY as usize * pw + SX as usize][0];
        assert!(preview_sel_tl > 0.4, "smart object preview keeps near-centre pixel bright: {preview_sel_tl}");

        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
        let st = app.session.active().unwrap();
        let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        for &(x, y) in &[(0, 0), (SX, SY), (SX + SW / 2, SY + SH / 2), (SX + SW - 1, SY + SH - 1)] {
            let preview_px = developed.processed[y as usize * pw + x as usize][0];
            let committed_px = surf.rgba(x, y)[0];
            assert!((preview_px - committed_px).abs() < 0.02, "smart object preview vs commit mismatch at ({x}, {y}): {preview_px} vs {committed_px}");
        }
    }

    #[test]
    fn preview_preserves_thin_selected_regions_at_nonzero_origin_when_downsampled() {
        // 1200×1200 canvas with two 1-px-wide selected lines (1000×1 + 1×1000) starting at odd
        // origin (101, 101). The 1000×1000 bounding box exceeds PROXY_SIDE (900), giving block
        // size k = 2. Single-point centre sampling skipped x = 101 and y = 101 completely; block-
        // averaged coverage preserves both lines in the proxy and in screen-sized passes.
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let ctx = app.ctx().clone();
        app.run("file.new", json!({"width": 1200, "height": 1200, "background": "white"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#808080"})).unwrap();
        app.run("select.rect", json!({"x": 101, "y": 101, "width": 1000, "height": 1})).unwrap();
        app.run("select.rect", json!({"x": 101, "y": 101, "width": 1, "height": 1000, "mode": "add"})).unwrap();

        open(&mut app, &ctx).unwrap();
        let initial_rev = settle_preview(&mut app, 0);

        let source = app.raw.as_ref().unwrap().source.clone();
        assert_eq!(describe(&app)["sourceSize"], json!([1000, 1000]));
        assert_eq!(source.block, 2, "1000×1000 selection over PROXY_SIDE=900 must downsample with block size 2");
        let (pw, ph) = (source.pw, source.ph);
        assert_eq!((pw, ph), (500, 500));

        let mask = source.selection.as_ref().expect("selection coverage");
        assert!((mask[0] - 0.75).abs() < 1e-4, "corner block (0, 0) covers 3 of 4 selected pixels: {}", mask[0]);
        assert!((mask[pw / 2] - 0.5).abs() < 1e-4, "top horizontal 1-px line has 0.5 block coverage: {}", mask[pw / 2]);
        assert!((mask[(ph / 2) * pw] - 0.5).abs() < 1e-4, "left vertical 1-px line has 0.5 block coverage: {}", mask[(ph / 2) * pw]);
        assert_eq!(mask[(ph / 2) * pw + (pw / 2)], 0.0, "unselected interior block has zero coverage");

        // Screen-sized coverage pass uses the exact same block-averaged footprint.
        let (_, area, detail_cov) = source.detail.lock().unwrap().input();
        let screen_cov = convert::box_coverage_until(&detail_cov, area, 2, &|| false).expect("screen coverage");
        assert_eq!(screen_cov.as_slice(), mask.as_slice(), "screen-sized coverage matches proxy coverage");

        // Apply exposure darkening and verify the thin selected lines visibly change in the proxy
        // while unselected interior blocks stay at mid-grey.
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": -3.0}}})).unwrap().unwrap();
        settle_preview(&mut app, initial_rev);

        let developed = source.developed().unwrap();
        let mid_grey = source.proxy[0][0];
        let corner = developed.processed[0][0];
        let horiz = developed.processed[pw / 2][0];
        let vert = developed.processed[(ph / 2) * pw][0];
        let interior = developed.processed[(ph / 2) * pw + (pw / 2)][0];
        assert!(corner < mid_grey - 0.2, "corner of thin selection visibly darkens: {corner} vs {mid_grey}");
        assert!(horiz < mid_grey - 0.15, "horizontal 1-px line visibly darkens: {horiz} vs {mid_grey}");
        assert!(vert < mid_grey - 0.15, "vertical 1-px line visibly darkens: {vert} vs {mid_grey}");
        assert!((interior - mid_grey).abs() < 1e-4, "unselected interior stays untouched: {interior} vs {mid_grey}");
    }
}
