//! Zoomed in, RAW Develop develops only the part on screen, and a pan or a zoom develops nothing it
//! has already (#21753).

use craft::host::queue::Cancel;
use craft::imaging::raw::RawDevelopSettings as CameraRaw;
use craft::ui::canvas::PixelRect as RasterRect;
use egui::{Color32, ColorImage};
use photocraft_geom::Rect;
use serde_json::json;

use super::convert::open_pixels;
use super::open::Coverage;
use super::*;
use crate::PhotocraftApp;

/// A 2400 × 1200 layer with fine detail (a one-pixel grid), so the proxy is a reduction, and the dialog open on it.
fn large_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 2400, "height": 1200})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#6080a0"})).unwrap();
    for x in (0..2400).step_by(7) {
        app.run("select.rect", json!({"x": x, "y": 0, "width": 1, "height": 1200})).unwrap();
        app.run("edit.fill", json!({"color": "#202020"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    let st = app.session.active().unwrap();
    let layer = st.active_layer.unwrap();
    let surface = st.doc.layer(layer).unwrap().surface().unwrap().clone();
    open_pixels(&mut app, &ctx, layer, surface, CameraRaw::default(), Coverage::None, Target::NewFilter(json!("pixels"))).unwrap();
    app
}

fn source(app: &PhotocraftApp) -> Arc<PcRawSource> {
    app.raw.as_ref().expect("RAW Develop is open").source.clone()
}

fn request(order: u64, settings: &CameraRaw, visible: RasterRect, zoom: f64) -> RawPreviewRequest {
    RawPreviewRequest::new(order, settings.clone(), None, visible, zoom)
}

/// Runs the refinement until the part on screen is refined.
fn wait_refined(app: &PhotocraftApp) {
    let source = source(app);
    for _ in 0..6000 {
        let mut detail = source.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        detail.refresh();
        if detail.ready {
            return;
        }
        assert!(detail.error.is_none(), "{:?}", detail.error);
        drop(detail);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the part on screen was never refined");
}

fn settings(f: impl FnOnce(&mut CameraRaw)) -> CameraRaw {
    let mut s = CameraRaw::default();
    f(&mut s);
    s
}

/// Two requests with the same settings and different parts on screen (a pan) start one proxy develop; new settings
/// start the next.
#[test]
fn a_pan_with_the_same_settings_starts_no_proxy_develop() {
    let app = large_app();
    let source = source(&app);
    let warm = settings(|s| s.exposure = 0.4);
    let before = source.proxy_develops.load(Ordering::Relaxed);
    // Below the proxy's scale, so only the proxy is developed.
    let first = source.preview(&request(1, &warm, RasterRect::new(0, 0, 2400, 1200), 0.2));
    let panned = source.preview(&request(1, &warm, RasterRect::new(300, 100, 2400, 1200), 0.2));
    first(&Cancel::new()).unwrap();
    panned(&Cancel::new()).unwrap();
    assert_eq!(source.proxy_develops.load(Ordering::Relaxed), before + 1, "the pan reused the frame of the same settings");
    let shown = source.developed().unwrap();
    assert_eq!(shown.settings, warm);
    let cooler = settings(|s| s.exposure = -0.4);
    source.preview(&request(1, &cooler, RasterRect::new(300, 100, 2400, 1200), 0.2))(&Cancel::new()).unwrap();
    assert_eq!(source.proxy_develops.load(Ordering::Relaxed), before + 2, "new settings are developed");
    assert!(source.developed().unwrap().revision > shown.revision);
}

/// A pan that cancels the running develop of the same settings still shows its frame: the settings did not change.
#[test]
fn a_develop_cancelled_by_a_pan_still_lands() {
    let app = large_app();
    let source = source(&app);
    let warm = settings(|s| s.saturation = 30.0);
    let job = source.preview(&request(1, &warm, RasterRect::new(0, 0, 2400, 1200), 0.2));
    let pan = source.preview(&request(1, &warm, RasterRect::new(50, 0, 2400, 1200), 0.2));
    let cancel = Cancel::new();
    cancel.cancel();
    job(&cancel).unwrap();
    assert_eq!(source.developed().map(|d| d.settings.clone()), Some(warm.clone()), "the cancelled develop of the same settings landed");
    let develops = source.proxy_develops.load(Ordering::Relaxed);
    pan(&Cancel::new()).unwrap();
    assert_eq!(source.proxy_develops.load(Ordering::Relaxed), develops);
    // A develop cancelled because the settings moved on does not land.
    let old = source.preview(&request(1, &settings(|s| s.saturation = -30.0), RasterRect::new(0, 0, 2400, 1200), 0.2));
    drop(source.preview(&request(1, &settings(|s| s.saturation = 60.0), RasterRect::new(0, 0, 2400, 1200), 0.2)));
    assert!(old(&cancel).is_err());
    assert_eq!(source.developed().map(|d| d.settings.saturation), Some(30.0));
}

/// At 100 % a settings change refines the part on screen and a margin, not the whole area; a pan refines only what came
/// into view, and a part refined for the same settings is reused.
#[test]
fn zoomed_in_only_the_part_on_screen_is_refined() {
    let app = large_app();
    let source = source(&app);
    let warm = settings(|s| s.exposure = 0.5);
    let visible = RasterRect::new(400, 300, 900, 700);
    drop(source.preview(&request(1, &warm, visible, 1.0)));
    let (developing, area) = {
        let mut detail = source.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        (detail.wait_started(), detail.area())
    };
    let on_screen = Rect::new(400, 300, 900, 700);
    assert!(developing.contains_rect(&on_screen), "the refinement covers the part on screen: {developing:?}");
    assert!(
        u64::from(developing.width()) * u64::from(developing.height()) * 4 < u64::from(area.width()) * u64::from(area.height()),
        "and not the whole area: {developing:?} of {area:?}"
    );
    wait_refined(&app);
    // Panned right by 200 pixels: only the strip that came into view is developed.
    drop(source.preview(&request(1, &warm, RasterRect::new(600, 300, 1100, 700), 1.0)));
    let strip = source.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner).developing().expect("the new strip is refined");
    assert!(strip.contains_rect(&Rect::new(964, 300, 1100, 700)), "{strip:?}");
    assert!(!strip.contains_rect(&on_screen), "what was refined is not developed again: {strip:?}");
    wait_refined(&app);
    // Back to the first part: everything there is refined, nothing starts.
    drop(source.preview(&request(1, &warm, visible, 1.0)));
    let detail = source.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(detail.ready && detail.developing().is_none(), "the refined part is reused after the pan");
    assert!(detail.refined().len() >= 2);
}

/// Zooming in from a view the proxy serves refines at once when the settings have rested: the zoom changes none.
#[test]
fn a_zoom_in_with_rested_settings_refines_at_once() {
    let app = large_app();
    let source = source(&app);
    let warm = settings(|s| s.exposure = 0.5);
    drop(source.preview(&request(1, &warm, RasterRect::new(0, 0, 2400, 1200), 0.2)));
    std::thread::sleep(std::time::Duration::from_millis(400));
    drop(source.preview(&request(1, &warm, RasterRect::new(400, 300, 900, 700), 1.0)));
    let detail = source.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(detail.developing().is_some(), "the zoom waited as if the settings had changed");
}

/// A stage that reads the whole frame (here the vignette, centred on the frame, and Dehaze, measured over it) refines
/// only the part on screen too (#21857).
#[test]
fn a_stage_that_reads_the_whole_frame_refines_only_the_part_on_screen() {
    let app = large_app();
    let source = source(&app);
    drop(source.preview(&request(1, &settings(|s| (s.vignette_amount, s.dehaze) = (-40.0, 30.0)), RasterRect::new(400, 300, 900, 700), 1.0)));
    let mut detail = source.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let developing = detail.wait_started();
    assert!(developing.contains_rect(&Rect::new(400, 300, 900, 700)) && developing != detail.area(), "{developing:?}");
}

/// What the canvas shows of a part refined on its own equals the whole develop there, with Detail's filters at their
/// widest (they reach past the part's edge).
#[test]
fn a_refined_part_shows_what_the_whole_develop_shows() {
    let app = large_app();
    let source = source(&app);
    let strong = settings(|s| {
        (s.exposure, s.saturation, s.sharpen_amount, s.sharpen_radius, s.sharpen_masking) = (0.3, 20.0, 150.0, 3.0, 40.0);
        (s.noise_luminance, s.noise_color, s.noise_color_detail) = (100.0, 100.0, 50.0);
    });
    drop(source.preview(&request(1, &strong, RasterRect::new(1000, 400, 1300, 700), 1.0)));
    wait_refined(&app);
    let read = |rect: RasterRect| {
        let mut out = ColorImage::filled([rect.width() as usize, rect.height() as usize], Color32::TRANSPARENT);
        source.after().read(rect, 1, &mut out);
        out.pixels
    };
    // The refined part's own edges, where a filter that stopped at the edge of what was developed would differ.
    let part = source.detail.lock().unwrap_or_else(std::sync::PoisonError::into_inner).refined()[0];
    assert!(part.contains_rect(&Rect::new(1000, 400, 1300, 700)), "{part:?}");
    let (left, top) = (RasterRect::new(part.x0, part.y0, part.x0 + 10, part.y1), RasterRect::new(part.x0, part.y0, part.x1, part.y0 + 4));
    let (shown_left, shown_top) = (read(left), read(top));
    // The whole develop, read the same way.
    let st = app.session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone();
    let area = Rect::new(0, 0, 2400, 1200);
    let inputs = DevelopInputs { pixel_scale: 1.0, ..source.inputs };
    let whole = photocraft_engine::lens_cmds::camera_raw_surface(&surface, area, &strong, &inputs);
    let display = &source.after.display;
    for (rect, shown) in [(left, shown_left), (top, shown_top)] {
        let expected =
            crate::dialogs::camera_raw_detail_ui::display_image(Rect::new(rect.x0, rect.y0, rect.x1, rect.y1), display, |r, out| whole.read_rgba_into(r, out));
        for (a, b) in shown.iter().zip(&expected.pixels) {
            let off = a.to_array().iter().zip(b.to_array()).map(|(x, y)| x.abs_diff(y)).max().unwrap_or(0);
            assert!(off <= 1, "the refined part differs from the whole develop: {a:?} vs {b:?} in {rect:?}");
        }
    }
}

/// A job whose settings were replaced before it ran develops nothing and does not take the claim from the newer job.
#[test]
fn a_job_for_replaced_settings_develops_nothing() {
    let app = large_app();
    let source = source(&app);
    let whole = RasterRect::new(0, 0, 2400, 1200);
    let stale = source.preview(&request(1, &settings(|s| s.exposure = 0.3), whole, 0.2));
    let newer = source.preview(&request(1, &settings(|s| s.exposure = -0.3), whole, 0.2));
    let before = source.proxy_develops.load(Ordering::Relaxed);
    assert!(stale(&Cancel::new()).is_err(), "the replaced settings are not developed");
    assert_eq!(source.proxy_develops.load(Ordering::Relaxed), before);
    assert!(source.developed().is_none() || source.developed().is_some_and(|d| d.settings.exposure != 0.3), "nothing of the old settings is shown");
    newer(&Cancel::new()).unwrap();
    assert_eq!(source.proxy_develops.load(Ordering::Relaxed), before + 1);
    assert_eq!(source.developed().map(|d| d.settings.exposure), Some(-0.3));
}

/// New settings whose proxy job is dropped unrun, then a rest: the requests below refine at once (their own proxy jobs are
/// no reason to wait), and no frame of these settings is shown.
fn rested_without_a_frame(source: &PcRawSource, settings: &CameraRaw) {
    drop(source.preview(&request(1, settings, RasterRect::new(0, 0, 2400, 1200), 0.2)));
    std::thread::sleep(std::time::Duration::from_millis(400));
}

/// A refinement that waits for the proxy's frame to run its develop at screen size does not wait on when a request of the
/// same settings no longer wants that develop (a zoom into the photo): the proxy jobs below never run.
#[test]
fn a_zoom_that_skips_the_screen_develop_ends_its_wait_for_the_proxy() {
    let app = large_app();
    let source = source(&app);
    let whole = RasterRect::new(0, 0, 2400, 1200);
    let warm = settings(|s| s.exposure = 0.4);
    rested_without_a_frame(&source, &warm);
    let fit = source.preview(&request(1, &warm, whole, 0.45));
    assert!(source.detail.lock().unwrap().developing().is_some(), "the refinement started with its develop at screen size");
    let zoomed = source.preview(&request(1, &warm, whole, 0.8));
    wait_refined(&app);
    assert!(source.developed().is_none(), "the refinement did not wait for the proxy of its settings");
    assert!(source.screen.lock().unwrap().is_none(), "and made no develop at screen size");
    drop((fit, zoomed));
}

/// Back at Fit while a refinement runs without a develop at screen size (it started zoomed in, or a zoom ended that
/// develop), the develop at screen size does not wait for it. The refinement is never collected here, so it stays the
/// running one.
#[test]
fn back_at_fit_the_screen_develop_does_not_wait_for_the_running_refinement() {
    for zooms in [&[0.45, 0.8, 0.45][..], &[0.8, 0.45]] {
        let app = large_app();
        let source = source(&app);
        let whole = RasterRect::new(0, 0, 2400, 1200);
        let warm = settings(|s| s.exposure = 0.4);
        rested_without_a_frame(&source, &warm);
        let mut jobs: Vec<_> = zooms.iter().map(|&zoom| source.preview(&request(1, &warm, whole, zoom))).collect();
        assert!(source.detail.lock().unwrap().developing().is_some(), "the refinement runs after zooms {zooms:?}");
        jobs.pop().unwrap()(&Cancel::new()).unwrap();
        let shown = || source.screen.lock().unwrap().as_ref().is_some_and(|(.., generation)| *generation == source.generation.load(Ordering::Relaxed));
        for _ in 0..6000 {
            if shown() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(shown(), "no develop at screen size after zooms {zooms:?}");
    }
}

/// The develop at screen size keeps its own picture before the colour stages: the preview's kept picture stays, so the next
/// change of a colour setting does not repeat the preview's tone stages.
#[test]
fn the_screen_develop_leaves_the_previews_toned_picture() {
    let app = large_app();
    let source = source(&app);
    let whole = RasterRect::new(0, 0, 2400, 1200);
    // Calibration keeps the develop on the CPU; the colour setting comes after the tone stages.
    let warm = settings(|s| (s.calibration_hue[0], s.shadows, s.saturation) = (20.0, 40.0, 30.0));
    source.preview(&request(1, &warm, whole, 0.45))(&Cancel::new()).unwrap();
    let kept = source.toned.lock().unwrap().as_ref().expect("the preview kept its picture after the tone stages").picture();
    wait_refined(&app);
    let (block, shown) = source
        .screen
        .lock()
        .unwrap()
        .as_ref()
        .map(|(block, base, generation)| (*block, (base.toned.clone(), *generation)))
        .expect("the develop at screen size ran");
    assert!(block > 1 && shown.1 == source.generation.load(Ordering::Relaxed));
    assert!(!Arc::ptr_eq(&source.toned, &shown.0), "the develop at screen size has its own slot");
    assert!(shown.0.lock().unwrap().is_some(), "and keeps its picture there");
    assert!(Arc::ptr_eq(&kept, &source.toned.lock().unwrap().as_ref().unwrap().picture()), "the preview's picture is still the one kept");
}

/// With the whole picture in view and more pixels on screen than the proxy has, a develop at screen size shows until the
/// refinement lands: closer to the refinement than the proxy is, and only while its settings are the ones shown.
#[test]
fn a_develop_at_screen_size_shows_before_the_whole_picture_is_refined() {
    let app = large_app();
    let source = source(&app);
    let whole = RasterRect::new(0, 0, 2400, 1200);
    let ask = |exposure: f32| request(1, &settings(|s| s.exposure = exposure), whole, 0.45);
    let pass = || {
        // As if none had run for these settings.
        *source.screen.lock().unwrap() = None;
        let (detail, generation) = (source.detail.lock().unwrap(), source.generation.load(Ordering::Relaxed));
        source.screen_pass(&ask(0.4), generation, &detail).expect("the view shows more pixels than the proxy has")
    };
    let read = |from: &dyn RasterSource| {
        let mut out = ColorImage::filled([1200, 600], Color32::TRANSPARENT);
        from.read(whole, 2, &mut out);
        out
    };
    source.preview(&ask(0.4))(&Cancel::new()).unwrap();
    wait_refined(&app);
    let shown = source.screen.lock().unwrap().as_ref().map(|(block, _, generation)| (*block, *generation));
    let (block, generation) = shown.expect("the refinement made a develop at screen size");
    assert!(block > 1 && block < source.block as usize, "finer than the proxy, coarser than the source: {block}");
    assert_eq!(generation, source.generation.load(Ordering::Relaxed), "the refinement showed its develop at screen size first");
    let (first, replaced) = (pass(), pass());
    let refined = read(&source.after);
    let off = |image: &ColorImage| -> u64 { image.pixels.iter().zip(&refined.pixels).map(|(a, b)| u64::from(a.r().abs_diff(b.r()))).sum() };
    // The proxy's frame again, then the pass.
    let shown = source.developed().unwrap();
    source.after.picture.replace(proxy::display_pixels(&shown.processed, source.pw, source.ph, &source.display), source.block);
    let proxy = off(&read(&*source.after.picture));
    first(&|| false);
    let screen = off(&read(&*source.after.picture));
    assert!(screen * 4 < proxy, "the screen-size develop is much closer to the refinement: {screen} against {proxy}");

    // The frame of newer settings lands after the pass has seen its own settings' frame, while it develops.
    *source.screen.lock().unwrap() = None;
    let landed = std::cell::Cell::new(false);
    let revision = std::cell::Cell::new(None);
    replaced(&|| {
        if !landed.replace(true) {
            source.preview(&request(1, &settings(|s| s.exposure = -0.4), whole, 0.2))(&Cancel::new()).unwrap();
            revision.set(Some(RasterSource::revision(&*source.after.picture)));
        }
        false
    });
    assert_eq!(Some(RasterSource::revision(&*source.after.picture)), revision.get(), "a pass for replaced settings shows nothing");
}
