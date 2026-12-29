//! The open-time dialog keeps its re-toned proxy per raw-stage setting, and the scope's counts are made only for a
//! frame that is shown while a scope asks for them (#21756).

use std::sync::{Arc, Mutex};

use craft::host::queue::Cancel;
use craft::imaging::raw::RawDevelopSettings as CameraRaw;
use craft::ui::canvas::PixelRect as RasterRect;
use photocraft_algo::camera_raw::DevelopInputs;
use photocraft_algo::histogram::RgbHistogram;

use super::open::raw_stage;
use super::proxy::{ProxyBase, ProxyJob, RawStage};
use super::*;

/// A 96 × 64 proxy with tonal variation and an open-time dialog's camera tone curve.
fn base(retoned: Arc<Mutex<Option<proxy::Retoned>>>) -> ProxyBase {
    let (w, h) = (96, 64);
    let proxy: Vec<[f32; 4]> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
            [0.05 + 0.8 * x, 0.1 + 0.6 * y, 0.3 + 0.4 * x * y, 1.0]
        })
        .collect();
    ProxyBase {
        proxy: Arc::new(proxy),
        selection: None,
        raw_curve: Some(Arc::new(vec![[0.01, 0.01], [0.05, 0.12], [0.3, 0.6], [1.0, 1.0]])),
        float: false,
        size: (w, h),
        full_w: w,
        gpu: None,
        source_key: crate::camera_raw_gpu::source_key(),
        inputs: DevelopInputs { encoding_gamma: 1.8, ..Default::default() },
        retoned,
        toned: Arc::default(),
    }
}

fn settings(f: impl FnOnce(&mut CameraRaw)) -> CameraRaw {
    let mut s = CameraRaw::default();
    f(&mut s);
    s
}

/// Apply the raw stage and then the RGB adjustments without a cache.
fn reference(base: &ProxyBase, p: &CameraRaw) -> Vec<[f32; 4]> {
    let (w, h) = base.size;
    let mut px = base.proxy.to_vec();
    raw_stage(p).retone_with_exposure(&mut px, w, h, base.raw_curve.as_ref().unwrap(), p.exposure);
    let mut rest = p.clone();
    rest.exposure = 0.0;
    (rest.shadows, rest.highlights, rest.clarity, rest.texture, rest.dehaze) = (0.0, 0.0, 0.0, 0.0, 0.0);
    photocraft_algo::camera_raw::develop(&mut px, w, h, &rest, &base.inputs, false);
    px
}

#[test]
fn exposure_stays_in_the_rgb_stage_without_a_usable_camera_curve() {
    let decreasing = vec![[0.0, 0.0], [0.5, 0.7], [1.0, 0.6]];
    let converted = vec![[0.0, 0.0], [0.5, 0.7], [1.0, 1.0]];
    for (gamma, curve) in [(1.8, None), (1.8, Some(vec![])), (1.8, Some(decreasing)), (1.0, Some(converted))] {
        let mut p = settings(|s| s.exposure = 2.0);
        let stage = RawStage::take(&mut p, curve.map(Arc::new).as_ref(), gamma);
        assert!(stage == RawStage::default());
        assert_eq!(p.exposure, 2.0);
    }
}

/// A change of a setting outside the raw stage reuses the re-toned proxy and its upload key; a raw-stage change makes a
/// new one; the frames are those of a develop that re-tones every time.
#[test]
fn the_retoned_proxy_is_kept_while_the_raw_stage_stays() {
    let kept = Arc::new(Mutex::new(None));
    let base = base(kept.clone());
    let lifted = |exposure: f32| settings(|s| (s.shadows, s.exposure) = (60.0, exposure));
    let run = |mut p: CameraRaw| base.retoned(RawStage::take(&mut p, base.raw_curve.as_ref(), base.inputs.encoding_gamma));
    let (first, key) = run(lifted(0.2));
    let mut saturated = lifted(0.2);
    saturated.saturation = 25.0;
    let (again, same_key) = run(saturated);
    assert!(Arc::ptr_eq(&first, &again) && key == same_key, "a saturation change keeps the re-tone and its upload");
    let (brighter, brighter_key) = run(lifted(0.7));
    assert!(brighter != first && brighter_key != key, "an exposure change needs new pixels and a new upload");
    let (other, other_key) = run(settings(|s| (s.shadows, s.exposure) = (20.0, 0.7)));
    assert!(!Arc::ptr_eq(&brighter, &other) && other_key != brighter_key, "a shadow change re-tones again");
    let (neutral, neutral_key) = run(settings(|s| s.saturation = 25.0));
    assert!(Arc::ptr_eq(&neutral, &base.proxy) && neutral_key == base.source_key, "neutral raw-stage sliders use the proxy itself");
    for p in [lifted(0.2), lifted(0.7), settings(|s| (s.highlights, s.saturation) = (-40.0, 25.0))] {
        let frame = ProxyJob { base: base.clone(), params: p.clone() }.run();
        let expected = reference(&base, &p);
        assert_eq!(frame.px, expected, "the kept re-tone develops the same pixels");
        assert_eq!(RgbHistogram::from_rgba(&frame.px).channels, RgbHistogram::from_rgba(&expected).channels);
    }
}

/// The CPU develop keeps its picture before the colour stages: with every stage on, a later stage's change reuses it, and
/// a change of any setting before them or of the source pixels does not. The pixels are always those of one whole develop.
#[test]
fn the_toned_proxy_is_kept_while_the_light_and_tone_settings_stay() {
    let full = settings(|s| {
        (s.temperature, s.tint, s.exposure, s.shadow_tint, s.dehaze) = (15.0, -10.0, 0.6, 20.0, 25.0);
        (s.calibration_hue[0], s.calibration_sat[1]) = (20.0, 30.0);
        (s.highlights, s.shadows, s.contrast, s.whites, s.blacks) = (-40.0, 50.0, 25.0, 40.0, -20.0);
        (s.texture, s.clarity, s.vibrance, s.saturation) = (30.0, 40.0, 20.0, 30.0);
        (s.curve_lights, s.hsl_hue[1], s.grade_shadows.sat) = (20.0, 20.0, 15.0);
        (s.sharpen_amount, s.noise_luminance, s.noise_color) = (60.0, 30.0, 30.0);
        (s.vignette_amount, s.grain_amount) = (-30.0, 25.0);
    });
    let change = |f: fn(&mut CameraRaw)| {
        let mut s = full.clone();
        f(&mut s);
        s
    };
    let later = [change(|s| s.saturation = -20.0), change(|s| s.sharpen_amount = 10.0), change(|s| s.grain_amount = 0.0)];
    let earlier = [
        change(|s| s.temperature = 0.0),
        change(|s| s.tint = 0.0),
        change(|s| s.exposure = 0.0),
        change(|s| s.shadow_tint = 0.0),
        change(|s| s.calibration_hue[0] = 0.0),
        change(|s| s.calibration_sat[1] = 0.0),
        change(|s| s.dehaze = 0.0),
        change(|s| s.highlights = 0.0),
        change(|s| s.shadows = 0.0),
        change(|s| s.contrast = 0.0),
        change(|s| s.whites = 0.0),
        change(|s| s.blacks = 0.0),
        change(|s| s.texture = 0.0),
        change(|s| s.clarity = 0.0),
    ];
    let mut base = base(Arc::default());
    base.raw_curve = None;
    let run = |base: &ProxyBase, p: &CameraRaw| {
        let (w, h) = base.size;
        let mut expected = base.proxy.to_vec();
        photocraft_algo::camera_raw::develop(&mut expected, w, h, p, &base.inputs, base.float);
        assert_eq!(ProxyJob { base: base.clone(), params: p.clone() }.run().px, expected, "one whole develop's pixels: {p:?}");
        base.toned.lock().unwrap().as_ref().unwrap().picture()
    };
    base.float = true;
    run(&base, &full);
    base.float = false;
    let kept = run(&base, &full);
    for p in &later {
        assert!(Arc::ptr_eq(&kept, &run(&base, p)), "a later stage's change keeps the picture");
    }
    let mut last = kept;
    for p in earlier.iter().chain([&full]) {
        let now = run(&base, p);
        assert!(!Arc::ptr_eq(&last, &now), "an earlier stage's change makes a new one: {p:?}");
        last = now;
    }
    let kept = last;
    base.proxy = Arc::new(base.proxy.iter().map(|q| [q[1], q[2], q[0], q[3]]).collect());
    base.source_key = crate::camera_raw_gpu::source_key();
    assert!(!Arc::ptr_eq(&kept, &run(&base, &full)), "other source pixels make a new one");
}

/// The scope's counts are not made for a frame no scope asked for; once the workspace asks, the next develop counts
/// them in its job, and the counts made on the ask match the job's.
#[test]
fn scope_counts_are_made_only_when_a_scope_asks() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#406080"})).unwrap();
    let st = app.session.active().unwrap();
    let layer = st.active_layer.unwrap();
    let surface = st.doc.layer(layer).unwrap().surface().unwrap().clone();
    super::convert::open_pixels(&mut app, &ctx, layer, surface, CameraRaw::default(), super::open::Coverage::None, Target::NewFilter(json!("pixels"))).unwrap();
    let source = app.raw.as_ref().unwrap().source.clone();
    let visible = RasterRect::new(0, 0, 64, 48);
    let warm = settings(|s| s.exposure = 0.5);
    source.preview(&RawPreviewRequest::new(1, warm.clone(), None, visible, 1.0))(&Cancel::new()).unwrap();
    assert!(source.developed().unwrap().scope.get().is_none(), "no scope asked: nothing counted");
    // The workspace shows a scope: the counts are made on the ask.
    let mut shown = false;
    source.scope(false, false, None, &mut |frame| shown = frame.is_some());
    assert!(shown);
    let lazy = source.developed().unwrap();
    assert!(lazy.scope.get().is_some());
    // The next develop counts them in its job.
    let cooler = settings(|s| s.exposure = -0.5);
    source.preview(&RawPreviewRequest::new(1, cooler.clone(), None, visible, 1.0))(&Cancel::new()).unwrap();
    assert!(source.developed().unwrap().scope.get().is_some(), "the job counted the scope it was asked for");
    // Both ways count the same.
    source.scope(false, false, None, &mut |_| {});
    source.preview(&RawPreviewRequest::new(1, warm.clone(), None, visible, 1.0))(&Cancel::new()).unwrap();
    let eager = source.developed().unwrap();
    assert_eq!(eager.settings, warm);
    assert!(eager.scope.get().is_some());
    assert_eq!(scope_ui::vectorscope_reply(source.scope_data(&eager), false, false), scope_ui::vectorscope_reply(source.scope_data(&lazy), false, false));
    assert_eq!(source.scope_data(&eager).clipping().0.shadows, source.scope_data(&lazy).clipping().0.shadows);
}
