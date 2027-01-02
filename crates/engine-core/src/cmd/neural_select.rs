//! VEXEL: subject detection with the BiRefNet model, run inside the app.
//!
//! No Python is needed. The model file is shipped in a `models` folder.
//! If anything goes wrong these functions return `None`, and the old
//! selection method is used instead.

use std::hash::{Hash, Hasher};
use std::sync::Mutex;

use photocraft_algo::segment::Sampler;
use photocraft_algo::selection::Region;
use photocraft_geom::Rect;

/// Finds the main subject inside `area`.
pub(crate) fn find(sampler: &dyn Sampler, area: Rect) -> Option<Region> {
    // The project's own tests must not depend on a large model file.
    if cfg!(test) {
        return None;
    }

    let width = area.width() as usize;
    let height = area.height() as usize;

    if width < 4 || height < 4 {
        return None;
    }

    // Read the picture. Transparent areas are shown to the model as white.
    let picture: Vec<[f32; 3]> = sampler
        .rgba(area)
        .into_iter()
        .map(|[r, g, b, a]| [r, g, b].map(|c| (c * a + (1.0 - a)).clamp(0.0, 1.0)))
        .collect();

    let mask = run_model(&picture, width, height)?;

    if mask.iter().all(|&v| v < 8) {
        return None;
    }

    Some(Region { bbox: area, mask })
}

/// Object Selection: finds the object inside the rectangle you dragged.
pub(super) fn find_in_rect(sampler: &dyn Sampler, canvas: Rect, rect: Rect) -> Option<Region> {
    // Keep the rectangle inside the picture.
    let area = Rect::new(
        rect.x0.max(canvas.x0),
        rect.y0.max(canvas.y0),
        rect.x1.min(canvas.x1),
        rect.y1.min(canvas.y1),
    );

    if area.x1 <= area.x0 || area.y1 <= area.y0 {
        return None;
    }

    find(sampler, area)
}

/// Resizes a grid of values smoothly (bilinear).
fn resize(source: &[f32], from: (usize, usize), to: (usize, usize)) -> Vec<f32> {
    let mut out = Vec::with_capacity(to.0 * to.1);

    for y in 0..to.1 {
        let fy = ((y as f32 + 0.5) * from.1 as f32 / to.1 as f32 - 0.5).max(0.0);
        let (y0, ty) = (fy as usize, fy.fract());
        let y1 = (y0 + 1).min(from.1 - 1);

        for x in 0..to.0 {
            let fx = ((x as f32 + 0.5) * from.0 as f32 / to.0 as f32 - 0.5).max(0.0);
            let (x0, tx) = (fx as usize, fx.fract());
            let x1 = (x0 + 1).min(from.0 - 1);

            let top = source[y0 * from.0 + x0] * (1.0 - tx) + source[y0 * from.0 + x1] * tx;
            let bottom = source[y1 * from.0 + x0] * (1.0 - tx) + source[y1 * from.0 + x1] * tx;

            out.push(top * (1.0 - ty) + bottom * ty);
        }
    }

    out
}

/// The web version has no model.
#[cfg(target_arch = "wasm32")]
fn run_model(_picture: &[[f32; 3]], _width: usize, _height: usize) -> Option<Vec<u8>> {
    None
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn warm_up() {}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::{progress, warm_up};
use native::run_model;

#[cfg(target_arch = "wasm32")]
pub(crate) fn progress() -> Option<Progress> {
    None
}

/// A short status for the model worker, displayed by the Object Selection canvas overlay.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Progress {
    pub fraction: f32,
    pub label: &'static str,
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use ort::session::Session;
    use ort::value::Tensor;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

    /// BiRefNet's fixed square input size.
    const SIZE: usize = 1024;

    /// MODNet's input is dynamic, but both dimensions must be divisible by 32.
    const MATTE_SHORT_SIDE: usize = 512;
    const MATTE_LONG_SIDE_LIMIT: usize = 1024;

    struct Model {
        session: Session,
        on_gpu: bool,
    }

    struct MatteModel {
        session: Session,
        on_gpu: bool,
    }

    /// Both sessions are retained for the life of the application.
    static MODEL: Mutex<Option<Model>> = Mutex::new(None);
    static MATTE_MODEL: Mutex<Option<MatteModel>> = Mutex::new(None);

    /// The last completed result avoids rerunning inference as the pointer moves over one image.
    static LAST: Mutex<Option<(u64, Vec<u8>)>> = Mutex::new(None);

    /// Shared progress state. The worker updates atomics; egui only reads them.
    static PROGRESS_USERS: AtomicUsize = AtomicUsize::new(0);
    static PROGRESS_STAGE: AtomicU8 = AtomicU8::new(0);
    static PROGRESS_PERCENT: AtomicU8 = AtomicU8::new(0);

    struct ProgressGuard;

    impl Drop for ProgressGuard {
        fn drop(&mut self) {
            PROGRESS_USERS.fetch_sub(1, Ordering::AcqRel);
        }
    }

    fn begin_progress() -> ProgressGuard {
        PROGRESS_PERCENT.store(2, Ordering::Relaxed);
        PROGRESS_STAGE.store(0, Ordering::Relaxed);
        PROGRESS_USERS.fetch_add(1, Ordering::AcqRel);
        ProgressGuard
    }

    fn set_progress(stage: u8, percent: u8) {
        PROGRESS_STAGE.store(stage, Ordering::Relaxed);
        PROGRESS_PERCENT.store(percent.min(99), Ordering::Relaxed);
    }

    pub(crate) fn progress() -> Option<Progress> {
        if PROGRESS_USERS.load(Ordering::Acquire) == 0 {
            return None;
        }

        let label = match PROGRESS_STAGE.load(Ordering::Relaxed) {
            0 => "Loading selection model…",
            1 => "Preparing image…",
            2 => "Detecting object…",
            3 => "Refining hair and edges…",
            _ => "Finishing selection…",
        };

        Some(Progress {
            fraction: f32::from(PROGRESS_PERCENT.load(Ordering::Relaxed)) / 100.0,
            label,
        })
    }

    /// Looks beside the executable first, then in the working directory.
    fn model_path(filename: &str) -> Option<PathBuf> {
        let beside_program = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("models").join(filename)));

        [beside_program, Some(PathBuf::from("models").join(filename))]
            .into_iter()
            .flatten()
            .find(|path| path.is_file())
    }

    /// Create a session with DirectML on Windows, or CPU when requested.
    ///
    /// The GPU flag is only returned after provider registration and model loading both succeed.
    fn load_session(path: &Path, use_gpu: bool) -> Result<(Session, bool), String> {
        let mut builder = Session::builder().map_err(|error| format!("Could not create ONNX session: {error}"))?;
        let mut on_gpu = false;

        #[cfg(windows)]
        if use_gpu {
            builder = builder
                .with_memory_pattern(false)
                .map_err(|error| format!("Could not disable DirectML memory patterns: {error}"))?;

            builder = builder
                .with_execution_providers([ort::ep::DirectML::default().build().error_on_failure()])
                .map_err(|error| format!("DirectML provider initialisation failed: {error}"))?;

            on_gpu = true;
        }

        #[cfg(not(windows))]
        let _ = use_gpu;

        let session = builder
            .commit_from_file(path)
            .map_err(|error| format!("Could not load {}: {error}", path.display()))?;

        Ok((session, on_gpu))
    }

    fn load_model(filename: &str, use_gpu: bool) -> Result<(Session, bool), String> {
        let path = model_path(filename).ok_or_else(|| format!("Model file not found: models/{filename}"))?;
        load_session(&path, use_gpu)
    }

    /// Try DirectML first. Preserve the exact failure before falling back to CPU.
    fn load_best() -> Option<Model> {
        #[cfg(windows)]
        {
            match load_model("birefnet.onnx", true) {
                Ok((session, on_gpu)) => {
                    eprintln!("VEXEL: BiRefNet loaded using {}", if on_gpu { "DirectML GPU" } else { "CPU" });
                    return Some(Model { session, on_gpu });
                }
                Err(error) => eprintln!("VEXEL: BiRefNet GPU initialisation failed: {error}"),
            }
        }

        match load_model("birefnet.onnx", false) {
            Ok((session, _)) => {
                eprintln!("VEXEL: BiRefNet loaded on the processor");
                Some(Model { session, on_gpu: false })
            }
            Err(error) => {
                eprintln!("VEXEL: BiRefNet could not be loaded: {error}");
                None
            }
        }
    }

    /// Load MODNet only when its optional model file is installed.
    fn load_matte_best() -> Option<MatteModel> {
        if model_path("modnet.onnx").is_none() {
            return None;
        }

        #[cfg(windows)]
        {
            match load_model("modnet.onnx", true) {
                Ok((session, on_gpu)) => {
                    eprintln!("VEXEL: MODNet loaded using {}", if on_gpu { "DirectML GPU" } else { "CPU" });
                    return Some(MatteModel { session, on_gpu });
                }
                Err(error) => eprintln!("VEXEL: MODNet GPU initialisation failed: {error}"),
            }
        }

        match load_model("modnet.onnx", false) {
            Ok((session, _)) => Some(MatteModel { session, on_gpu: false }),
            Err(error) => {
                eprintln!("VEXEL: MODNet could not be loaded: {error}");
                None
            }
        }
    }

    /// Loads both available models in the background while the application starts.
    pub(crate) fn warm_up() {
        if cfg!(test) {
            return;
        }

        static ONCE: std::sync::Once = std::sync::Once::new();

        ONCE.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("vexel-selection-model-warmup".into())
                .spawn(|| {
                    let _progress = begin_progress();
                    set_progress(0, 5);

                    if let Ok(mut model) = MODEL.lock()
                        && model.is_none()
                    {
                        *model = load_best();
                    }

                    set_progress(0, 65);

                    if model_path("modnet.onnx").is_some()
                        && let Ok(mut model) = MATTE_MODEL.lock()
                        && model.is_none()
                    {
                        *model = load_matte_best();
                    }
                });
        });
    }

    /// Run BiRefNet. Its output is a single 1024 × 1024 foreground logit plane.
    fn infer(session: &mut Session, input: &[f32]) -> Result<Vec<f32>, String> {
        let tensor = Tensor::from_array((vec![1usize, 3, SIZE, SIZE], input.to_vec()))
            .map_err(|error| format!("Could not create BiRefNet input tensor: {error}"))?;
        let outputs = session
            .run(ort::inputs![tensor])
            .map_err(|error| format!("BiRefNet inference failed: {error}"))?;

        if outputs.len() == 0 {
            return Err("BiRefNet returned no output tensor".to_owned());
        }
        let output = &outputs[outputs.len() - 1];
        let (_, values) = output
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("Could not read BiRefNet output tensor: {error}"))?;

        if values.len() != SIZE * SIZE {
            return Err(format!("BiRefNet returned {} values; expected {}", values.len(), SIZE * SIZE));
        }

        Ok(values.iter().map(|value| 1.0 / (1.0 + (-value).exp())).collect())
    }

    /// Resize a cropped RGB image to MODNet's dynamic, multiple-of-32 input dimensions.
    fn matte_dimensions(width: usize, height: usize) -> (usize, usize) {
        let scale = (MATTE_SHORT_SIDE as f32 / width.min(height) as f32)
            .min(MATTE_LONG_SIDE_LIMIT as f32 / width.max(height) as f32);
        let round_32 = |value: f32| ((value / 32.0).round() as usize).max(1) * 32;
        (round_32(width as f32 * scale), round_32(height as f32 * scale))
    }

    /// MODNet expects RGB values normalised to [-1, 1] and returns a soft alpha matte.
    fn infer_matte(session: &mut Session, picture: &[[f32; 3]], width: usize, height: usize) -> Result<Vec<f32>, String> {
        let (net_width, net_height) = matte_dimensions(width, height);
        let mut input = Vec::with_capacity(3 * net_width * net_height);

        for channel in 0..3 {
            let plane: Vec<f32> = picture.iter().map(|pixel| pixel[channel]).collect();
            let resized = resize(&plane, (width, height), (net_width, net_height));
            input.extend(resized.into_iter().map(|value| value * 2.0 - 1.0));
        }

        let tensor = Tensor::from_array((vec![1usize, 3, net_height, net_width], input))
            .map_err(|error| format!("Could not create MODNet input tensor: {error}"))?;
        let outputs = session
            .run(ort::inputs![tensor])
            .map_err(|error| format!("MODNet inference failed: {error}"))?;
        if outputs.len() == 0 {
            return Err("MODNet returned no output tensor".to_owned());
        }
        let output = &outputs[0];
        let (_, values) = output
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("Could not read MODNet output tensor: {error}"))?;

        if values.len() != net_width * net_height {
            return Err(format!("MODNet returned {} values; expected {}", values.len(), net_width * net_height));
        }

        let matte: Vec<f32> = values.iter().map(|value| value.clamp(0.0, 1.0)).collect();
        Ok(resize(&matte, (net_width, net_height), (width, height)))
    }

    /// Refine a likely portrait's soft boundary with MODNet.
    ///
    /// The model is optional. It is only accepted when its foreground agrees with BiRefNet's
    /// confident interior, which prevents a portrait model from replacing arbitrary object masks.
    fn refine_hair(picture: &[[f32; 3]], width: usize, height: usize, base: &[u8]) -> Option<Vec<u8>> {
        let mut left = width;
        let mut top = height;
        let mut right = 0usize;
        let mut bottom = 0usize;

        for y in 0..height {
            for x in 0..width {
                if base[y * width + x] >= 20 {
                    left = left.min(x);
                    top = top.min(y);
                    right = right.max(x + 1);
                    bottom = bottom.max(y + 1);
                }
            }
        }

        if right <= left || bottom <= top {
            return None;
        }

        let margin = ((right - left).max(bottom - top) as f32 * 0.18).round() as usize;
        left = left.saturating_sub(margin);
        top = top.saturating_sub(margin);
        right = right.saturating_add(margin).min(width);
        bottom = bottom.saturating_add(margin).min(height);

        let crop_width = right - left;
        let crop_height = bottom - top;
        if crop_width < 64 || crop_height < 64 {
            return None;
        }

        let mut crop = Vec::with_capacity(crop_width * crop_height);
        for y in top..bottom {
            crop.extend_from_slice(&picture[y * width + left..y * width + right]);
        }

        let mut matte_model = MATTE_MODEL.lock().ok()?;
        if matte_model.is_none() {
            *matte_model = load_matte_best();
        }
        let (first_attempt, was_gpu) = {
            let model = matte_model.as_mut()?;
            (infer_matte(&mut model.session, &crop, crop_width, crop_height), model.on_gpu)
        };

        let matte = match first_attempt {
            Ok(matte) => matte,
            Err(error) if was_gpu => {
                eprintln!("VEXEL: MODNet DirectML inference failed: {error}; retrying on CPU");
                let path = model_path("modnet.onnx")?;
                let (session, _) = match load_session(&path, false) {
                    Ok(session) => session,
                    Err(load_error) => {
                        eprintln!("VEXEL: MODNet CPU fallback could not load: {load_error}");
                        return None;
                    }
                };
                *matte_model = Some(MatteModel { session, on_gpu: false });
                infer_matte(&mut matte_model.as_mut()?.session, &crop, crop_width, crop_height).ok()?
            }
            Err(error) => {
                eprintln!("VEXEL: MODNet CPU inference failed: {error}");
                return None;
            }
        };

        // Require agreement on the solid object before trusting the portrait matte.
        let mut core_pixels = 0usize;
        let mut agreeing_pixels = 0usize;
        for y in top..bottom {
            for x in left..right {
                let index = y * width + x;
                if base[index] >= 220 {
                    core_pixels += 1;
                    let matte_index = (y - top) * crop_width + (x - left);
                    if matte[matte_index] >= 0.40 {
                        agreeing_pixels += 1;
                    }
                }
            }
        }

        if core_pixels == 0 || (agreeing_pixels as f32 / core_pixels as f32) < 0.55 {
            return None;
        }

        let mut refined = base.to_vec();
        for y in top..bottom {
            for x in left..right {
                let index = y * width + x;
                let alpha = f32::from(base[index]) / 255.0;
                let hair_alpha = matte[(y - top) * crop_width + (x - left)];

                // Preserve the confident interior; use the matting result around uncertain edges.
                let value = if alpha >= 0.96 {
                    alpha.max(hair_alpha * 0.90)
                } else if alpha <= 0.02 && hair_alpha <= 0.025 {
                    0.0
                } else {
                    alpha * 0.30 + hair_alpha * 0.70
                };

                refined[index] = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }

        Some(refined)
    }

    pub(super) fn run_model(picture: &[[f32; 3]], width: usize, height: usize) -> Option<Vec<u8>> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (width, height).hash(&mut hasher);
        for pixel in picture {
            pixel.map(f32::to_bits).hash(&mut hasher);
        }
        let key = hasher.finish();

        if let Some((last_key, mask)) = LAST.lock().ok()?.as_ref()
            && *last_key == key
        {
            return Some(mask.clone());
        }

        let _progress = begin_progress();
        set_progress(0, 3);

        // Serialise access to the ONNX session: `Session::run` requires mutable access.
        let mut model = MODEL.lock().ok()?;
        if model.is_none() {
            *model = load_best();
        }

        set_progress(1, 12);

        // BiRefNet expects ImageNet-normalised RGB planes.
        let mean = [0.485, 0.456, 0.406];
        let spread = [0.229, 0.224, 0.225];
        let mut input = Vec::with_capacity(3 * SIZE * SIZE);

        for channel in 0..3 {
            let plane: Vec<f32> = picture.iter().map(|pixel| pixel[channel]).collect();
            let small = resize(&plane, (width, height), (SIZE, SIZE));
            input.extend(small.into_iter().map(|value| (value - mean[channel]) / spread[channel]));
        }

        set_progress(2, 30);

        let (first_attempt, was_gpu) = {
            let loaded = model.as_mut()?;
            (infer(&mut loaded.session, &input), loaded.on_gpu)
        };

        let raw = match first_attempt {
            Ok(mask) => mask,
            Err(error) if was_gpu => {
                eprintln!("VEXEL: BiRefNet DirectML inference failed: {error}; retrying on CPU");
                let (session, _) = match load_model("birefnet.onnx", false) {
                    Ok(session) => session,
                    Err(load_error) => {
                        eprintln!("VEXEL: BiRefNet CPU fallback could not load: {load_error}");
                        return None;
                    }
                };
                *model = Some(Model { session, on_gpu: false });
                infer(&mut model.as_mut()?.session, &input).ok()?
            }
            Err(error) => {
                eprintln!("VEXEL: BiRefNet CPU inference failed: {error}");
                return None;
            }
        };

        set_progress(2, 72);

        let mut mask: Vec<u8> = resize(&raw, (SIZE, SIZE), (width, height))
            .into_iter()
            .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();

        // MODNet is a lightweight portrait matting pass (~26 MB). It is optional so VEXEL still
        // works when only BiRefNet is packaged, and its result is guarded by an overlap check.
        if model_path("modnet.onnx").is_some() {
            set_progress(3, 78);
            if let Some(refined) = refine_hair(picture, width, height, &mask) {
                mask = refined;
            }
        }

        set_progress(4, 96);
        if let Ok(mut last) = LAST.lock() {
            *last = Some((key, mask.clone()));
        }

        Some(mask)
    }
}
/// Every separate object in the model's mask. Used to highlight them all.
pub(super) fn all_objects(sampler: &dyn Sampler, canvas: Rect) -> Vec<Region> {
    let Some(full) = find(sampler, canvas) else { return Vec::new() };

    let width = canvas.width() as usize;
    let height = canvas.height() as usize;

    // Ignore tiny specks (under 0.2% of the picture).
    let smallest = width * height / 500;

    let mut seen = vec![false; width * height];
    let mut objects = Vec::new();

    for start in 0..width * height {
        if seen[start] || full.mask[start] < 128 {
            continue;
        }

        let (region, size) = piece(&full.mask, canvas, start, &mut seen);

        if size >= smallest {
            objects.push(region);
        }
    }

    objects
}

/// Collects all pixels touching `start`. Returns the object and its pixel count.
fn piece(full: &[u8], canvas: Rect, start: usize, seen: &mut [bool]) -> (Region, usize) {
    let width = canvas.width() as usize;
    let height = canvas.height() as usize;

    let mut pixels = Vec::new();
    let mut waiting = vec![start];
    seen[start] = true;

    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);

    while let Some(i) = waiting.pop() {
        let (x, y) = (i % width, i / width);
        pixels.push(i);

        (left, top) = (left.min(x), top.min(y));
        (right, bottom) = (right.max(x + 1), bottom.max(y + 1));

        // Soft edge pixels are kept, but we only spread from solid ones.
        if full[i] < 128 {
            continue;
        }

        let neighbours = [
            (x > 0).then(|| i - 1),
            (x + 1 < width).then(|| i + 1),
            (y > 0).then(|| i - width),
            (y + 1 < height).then(|| i + width),
        ];

        for n in neighbours.into_iter().flatten() {
            if !seen[n] && full[n] > 0 {
                seen[n] = true;
                waiting.push(n);
            }
        }
    }

    // Copy the object into a mask the size of its own rectangle.
    let mut mask = vec![0u8; (right - left) * (bottom - top)];

    for &i in &pixels {
        let (x, y) = (i % width, i / width);
        mask[(y - top) * (right - left) + (x - left)] = full[i];
    }

    let bbox = Rect::new(
        canvas.x0 + left as i32,
        canvas.y0 + top as i32,
        canvas.x0 + right as i32,
        canvas.y0 + bottom as i32,
    );

    (Region { bbox, mask }, pixels.len())
}

/// Hover and click: only the piece of the model's mask under the pointer.
pub(super) fn object_at(sampler: &dyn Sampler, canvas: Rect, x: f32, y: f32) -> Option<Region> {
    let full = find(sampler, canvas)?;

    let width = canvas.width() as usize;
    let height = canvas.height() as usize;

    let px = x.floor() as i64 - i64::from(canvas.x0);
    let py = y.floor() as i64 - i64::from(canvas.y0);

    if px < 0 || py < 0 || px >= width as i64 || py >= height as i64 {
        return None;
    }

    let start = py as usize * width + px as usize;

    if full.mask[start] < 128 {
        return None; // the pointer is not on a detected object
    }

    // Spread out from the pointer to every touching selected pixel.
    let mut mask = vec![0u8; width * height];
    let mut waiting = vec![start];
    mask[start] = full.mask[start];

    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);

    while let Some(i) = waiting.pop() {
        let (cx, cy) = (i % width, i / width);

        (left, top) = (left.min(cx), top.min(cy));
        (right, bottom) = (right.max(cx + 1), bottom.max(cy + 1));

        // Soft edge pixels are kept, but we only spread from solid ones.
        if full.mask[i] < 128 {
            continue;
        }

        let neighbours = [
            (cx > 0).then(|| i - 1),
            (cx + 1 < width).then(|| i + 1),
            (cy > 0).then(|| i - width),
            (cy + 1 < height).then(|| i + width),
        ];

        for n in neighbours.into_iter().flatten() {
            if mask[n] == 0 && full.mask[n] > 0 {
                mask[n] = full.mask[n];
                waiting.push(n);
            }
        }
    }

    // Cut the result down to the object's own rectangle.
    let mut cropped = Vec::with_capacity((right - left) * (bottom - top));

    for row in top..bottom {
        cropped.extend_from_slice(&mask[row * width + left..row * width + right]);
    }

    let bbox = Rect::new(
        canvas.x0 + left as i32,
        canvas.y0 + top as i32,
        canvas.x0 + right as i32,
        canvas.y0 + bottom as i32,
    );

    Some(Region { bbox, mask: cropped })
}
