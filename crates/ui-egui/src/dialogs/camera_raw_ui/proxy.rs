#[cfg(not(target_arch = "wasm32"))]
use super::PARALLEL_MIN_PIXELS;
use super::open::raw_stage;
use craft::imaging::raw::RawDevelopSettings as CameraRaw;
#[cfg(test)]
use craft::imaging::ui::raw_develop::RawPreviewRequest;
use photocraft_algo::camera_raw::DevelopInputs;
use photocraft_io::raw::Tone;
use std::sync::{Arc, Mutex};

/// What every develop of one open raw shares: the proxy and the inputs the source keeps between
/// requests. A request adds the settings.
#[derive(Clone)]
pub(crate) struct ProxyBase {
    pub(crate) proxy: std::sync::Arc<Vec<[f32; 4]>>,
    pub(crate) selection: Option<std::sync::Arc<Vec<f32>>>,
    pub(crate) raw_curve: Option<std::sync::Arc<Vec<[f32; 2]>>>,
    pub(crate) float: bool,
    pub(crate) size: (usize, usize),
    pub(crate) full_w: usize,
    pub(crate) gpu: Option<crate::camera_raw_gpu::CameraRawGpu>,
    pub(crate) source_key: u64,
    /// The develop's inputs besides the settings (seed, pixel scale, encoding gamma).
    pub(crate) inputs: DevelopInputs,
    /// The open-time dialog's last re-toned proxy, shared by every job of the proxy's pixels; the develop at screen size
    /// has its own base and its own slot (`PcRawSource::screen_pass`).
    pub(crate) retoned: Arc<Mutex<Option<Retoned>>>,
    /// The CPU develop's last picture before its colour stages, shared and kept apart the same way.
    pub(crate) toned: Arc<Mutex<Option<Toned>>>,
}

/// Settings applied in linear light in both the proxy and the detail preview.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct RawStage {
    pub(crate) tone: Tone,
    exposure: f32,
}

impl RawStage {
    /// Leave the RGB adjustments in `p`. A filter has no camera curve.
    pub(crate) fn take(p: &mut CameraRaw, curve: Option<&Arc<Vec<[f32; 2]>>>, encoding_gamma: f32) -> Self {
        let Some(curve) = curve else { return Self::default() };
        let tone = raw_stage(p);
        (p.shadows, p.highlights, p.clarity, p.texture, p.dehaze) = (0.0, 0.0, 0.0, 0.0, 0.0);
        // The inverse assumes the original ProPhoto encoding. Keep RGB exposure after
        // profile conversion or if the camera curve is missing or decreases.
        let exposure =
            if encoding_gamma == 1.8 && curve.len() >= 2 && curve.windows(2).all(|w| w[0][1] <= w[1][1]) { std::mem::take(&mut p.exposure) } else { 0.0 };
        Self { tone, exposure }
    }

    pub(crate) fn apply(self, px: &mut [[f32; 4]], w: usize, h: usize, curve: &[[f32; 2]]) {
        self.tone.retone_with_exposure(px, w, h, curve, self.exposure);
    }
}

/// The proxy re-toned for one raw-stage setting under one camera tone curve: kept while
/// those stay, so a change of another setting neither copies nor re-tones the proxy, and the GPU reuses
/// the upload `key` names.
pub(crate) struct Retoned {
    tone: RawStage,
    curve: Arc<Vec<[f32; 2]>>,
    px: Arc<Vec<[f32; 4]>>,
    key: u64,
}

/// The proxy after the CPU develop's light and tone stages, kept while their settings stay: a change of a
/// colour, detail or effect setting then runs only the stages after them.
pub(crate) struct Toned {
    /// Names the pixels the develop started from.
    key: u64,
    settings: CameraRaw,
    px: Arc<Vec<[f32; 4]>>,
}

#[cfg(test)]
impl Toned {
    pub(crate) fn picture(&self) -> Arc<Vec<[f32; 4]>> {
        self.px.clone()
    }
}

/// `p` as the settings of the develop's stages up to Whites and Blacks, and those of the stages after them.
/// One develop with each, in this order, makes the picture of one develop with `p`.
fn split_after_tone(p: &CameraRaw) -> (CameraRaw, CameraRaw) {
    let (mut tone, mut rest) = (CameraRaw::default(), p.clone());
    macro_rules! move_to_tone {
        ($($field:ident),*) => { $(std::mem::swap(&mut tone.$field, &mut rest.$field);)* };
    }
    move_to_tone!(temperature, tint, exposure, shadow_tint, calibration_hue, calibration_sat, dehaze);
    move_to_tone!(highlights, shadows, contrast, texture, clarity, whites, blacks);
    (tone, rest)
}

impl ProxyBase {
    /// The CPU develop of `input` (named by `key`) with `p`; `None` when `stop` ended it.
    fn develop_on_cpu(&self, input: &[[f32; 4]], key: u64, p: &CameraRaw, inputs: &DevelopInputs, stop: &dyn Fn() -> bool) -> Option<Vec<[f32; 4]>> {
        let (w, h) = self.size;
        let develop = |from: &[[f32; 4]], p: &CameraRaw, float: bool| {
            let mut px = from.to_vec();
            photocraft_algo::camera_raw::develop_until(&mut px, w, h, p, inputs, float, stop).then_some(px)
        };
        let (tone, rest) = split_after_tone(p);
        if tone.is_identity() || rest.is_identity() {
            return develop(input, p, self.float);
        }
        // Locked only to look up and to store, never while developing: a develop on the UI thread must not wait
        // behind a background one, and a job waiting for the lock cannot ask `stop`. Jobs that miss together
        // each develop, and the last one stores.
        let lock = || self.toned.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let kept = lock().as_ref().filter(|t| t.key == key && t.settings == tone).map(|t| t.px.clone());
        let px = match kept {
            Some(px) => px,
            None => {
                // As a float develop: only the last stage clips to 0..1.
                let px = Arc::new(develop(input, &tone, true)?);
                *lock() = Some(Toned { key, settings: tone, px: px.clone() });
                px
            }
        };
        develop(&px, &rest, self.float)
    }

    /// The pixels a develop with the raw-stage setting `tone` starts from, and the key of their GPU
    /// upload: the proxy itself outside the open-time dialog and for a neutral `tone` (re-toning
    /// changes nothing then), else the proxy re-toned, kept for the next job with the same `tone`.
    pub(crate) fn retoned(&self, tone: RawStage) -> (Arc<Vec<[f32; 4]>>, u64) {
        let Some(curve) = self.raw_curve.as_ref().filter(|_| tone != RawStage::default()) else { return (self.proxy.clone(), self.source_key) };
        let mut kept = self.retoned.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(r) = kept.as_ref().filter(|r| r.tone == tone && Arc::ptr_eq(&r.curve, curve)) {
            return (r.px.clone(), r.key);
        }
        let (pw, ph) = self.size;
        let mut px = self.proxy.to_vec();
        tone.apply(&mut px, pw, ph, curve);
        let r = Retoned { tone, curve: curve.clone(), px: Arc::new(px), key: crate::camera_raw_gpu::source_key() };
        let out = (r.px.clone(), r.key);
        *kept = Some(r);
        out
    }
}

/// Everything one develop of the proxy reads, owned, so it can run off the UI thread.
pub(crate) struct ProxyJob {
    pub(crate) base: ProxyBase,
    /// The settings as the request carries them.
    pub(crate) params: CameraRaw,
}

/// A developed proxy. Its histogram and the picture the canvas shows are made only for a frame that is
/// shown (`PcRawSource::develop`), not for one a newer develop has already replaced.
pub(crate) struct ProxyFrame {
    pub(crate) px: Vec<[f32; 4]>,
    pub(crate) ms: f64,
    pub(crate) develop_ms: f64,
    pub(crate) backend: &'static str,
}

/// `px` (straight RGBA, `w` × `h`) as the canvas shows it, converted in bands across cores (#4682),
/// not as a whole copy on one thread.
pub(crate) fn display_pixels(px: &[[f32; 4]], w: usize, h: usize, display: &photocraft_engine::display_color::CanvasDisplay) -> egui::ColorImage {
    crate::dialogs::camera_raw_detail_ui::display_image(photocraft_geom::Rect::new(0, 0, w as i32, h as i32), display, |r, out| {
        let start = (r.y0.max(0) as usize).saturating_mul(w);
        if let Some(src) = px.get(start..start.saturating_add(out.len())) {
            out.copy_from_slice(src);
        }
    })
}

impl ProxyJob {
    /// The develop of `request` over `base`: its settings as they are.
    #[cfg(test)]
    pub(crate) fn from_request(request: &RawPreviewRequest, base: &ProxyBase) -> Self {
        Self { base: base.clone(), params: request.settings.clone() }
    }

    pub(crate) fn run(self) -> ProxyFrame {
        // Never asked to stop, the develop finishes: the fallback is not reached.
        let fallback = self.base.proxy.clone();
        self.run_until(&|| false).unwrap_or_else(|| ProxyFrame { px: fallback.to_vec(), ms: 0.0, develop_ms: 0.0, backend: "cpu" })
    }

    /// [`run`](Self::run), asking `stop` between the CPU develop's stages: `None` when it ended early. The GPU's
    /// develop is one pass and runs to its end.
    pub(crate) fn run_until(self, stop: &dyn Fn() -> bool) -> Option<ProxyFrame> {
        let ProxyJob { base, params } = self;
        let t0 = crate::gpu_canvas::now_ms();
        let (pw, ph) = base.size;
        let mut p = params;
        let inputs = DevelopInputs { pixel_scale: (pw as f32 / base.full_w.max(1) as f32).min(1.0), ..base.inputs };
        // The open-time dialog applies the raw-stage sliders to the proxy by re-toning it (kept per
        // raw-stage setting); the develop then leaves them out.
        let tone = RawStage::take(&mut p, base.raw_curve.as_ref(), inputs.encoding_gamma);
        let (input, key) = base.retoned(tone);
        let develop_start = crate::gpu_canvas::now_ms();
        let (mut px, backend) = match base
            .gpu
            .as_ref()
            .and_then(|g| g.develop(crate::camera_raw_gpu::ProxyPixels { px: &input, key: Some(key), w: pw, h: ph }, &p, &inputs, base.float))
        {
            Some(out) => (out, "gpu"),
            None => (base.develop_on_cpu(&input, key, &p, &inputs, stop)?, "cpu"),
        };
        let develop_ms = crate::gpu_canvas::now_ms() - develop_start;
        let ProxyBase { proxy, selection, .. } = base;
        if let Some(mask) = &selection {
            let blend = |(out, (original, coverage)): (&mut [f32; 4], (&[f32; 4], &f32))| {
                for (out, original) in out.iter_mut().zip(original) {
                    *out = *original + (*out - *original) * coverage;
                }
            };
            // Each pixel is independent, so bands of the proxy blend in parallel (#211, P36).
            #[cfg(not(target_arch = "wasm32"))]
            {
                use rayon::prelude::*;
                px.par_iter_mut().zip(proxy.par_iter().zip(mask.par_iter())).with_min_len(PARALLEL_MIN_PIXELS).for_each(blend);
            }
            #[cfg(target_arch = "wasm32")]
            px.iter_mut().zip(proxy.iter().zip(mask.iter())).for_each(blend);
        }
        Some(ProxyFrame { px, ms: crate::gpu_canvas::now_ms() - t0, develop_ms, backend })
    }
}
