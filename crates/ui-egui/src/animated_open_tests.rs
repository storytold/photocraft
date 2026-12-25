//! File › Open on an animated GIF or WebP: opens directly as a frame animation (one layer per
//! frame, only the first layer visible, frames in Window › Timeline) with no open prompt. Still
//! GIFs and WebPs open as single-layer still images.

use crate::{PhotocraftApp, Services};
use egui::vec2;
use egui_kittest::Harness;
use photocraft_codecs::web::{GifFrame, WebpFrame, encode_gif_animated, encode_webp_animated};
use photocraft_engine::Session;

/// An animated GIF of `n` solid 3×2 frames, 50 ms each.
fn gif(n: usize) -> Vec<u8> {
    let frames: Vec<GifFrame> =
        (0..n).map(|i| GifFrame { indices: vec![0; 6], palette: vec![[(i * 40) as u8, 0, 0]], transparent: None, delay_cs: 5 }).collect();
    encode_gif_animated(3, 2, &frames, true).unwrap()
}

fn webp(n: usize) -> Vec<u8> {
    let frames: Vec<WebpFrame> = (0..n).map(|i| WebpFrame { rgba: [(i * 100) as u8, 0, 0, 255].repeat(6), delay_ms: 100 }).collect();
    encode_webp_animated(3, 2, &frames, 0).unwrap()
}

fn harness(background: bool) -> Harness<'static, PhotocraftApp> {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::new(
            Session::new(),
            Services {
                import: Some(Box::new(|name, bytes, opts| {
                    photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
                })),
                ..Default::default()
            },
        )
    });
    h.state_mut().background_jobs = background;
    h.run_steps(3);
    h
}

/// Run frames until no open is still reading.
fn settle(h: &mut Harness<'static, PhotocraftApp>) {
    for _ in 0..200 {
        h.run_steps(2);
        if h.state().jobs.opens.is_empty() && h.state().session.jobs().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run_steps(6);
}

fn open(h: &mut Harness<'static, PhotocraftApp>, name: &str, bytes: &[u8]) {
    h.state_mut().open_file(&format!("/pics/{name}"), bytes).unwrap();
    settle(h);
}

#[test]
fn animated_gif_and_webp_open_directly_as_frame_animations_without_prompting() {
    for background in [false, true] {
        for (name, bytes, expected_frames) in [("a.gif", gif(3), 3usize), ("a.webp", webp(2), 2usize)] {
            let mut h = harness(background);
            open(&mut h, name, &bytes);
            assert!(h.state().ui.dialogs.is_empty(), "{name}, background {background}: should not prompt");
            let st = h.state().session.active().unwrap();
            assert_eq!(st.path.as_deref(), Some(format!("/pics/{name}")).as_deref());
            let doc = &st.doc;
            assert_eq!(doc.layers.len(), expected_frames, "{name}, background {background}");
            assert!(doc.layers[0].visible, "{name}: first layer starts visible");
            assert!(doc.layers[1..].iter().all(|l| !l.visible), "{name}: later layers start hidden");
            assert_eq!(doc.frame_animation.as_ref().map(|a| a.frames.len()), Some(expected_frames), "{name}, background {background}");
            assert!(doc.layers[0].video.is_none(), "{name}: opens as frame animation, not video layer");
        }
    }
}

#[test]
fn animated_files_from_disk_open_directly_and_finish_their_batch() {
    let dir = tempfile::tempdir().unwrap();
    let gif_path = dir.path().join("a.gif");
    let webp_path = dir.path().join("b.webp");
    std::fs::write(&gif_path, gif(3)).unwrap();
    std::fs::write(&webp_path, webp(2)).unwrap();
    for background in [false, true] {
        let mut h = harness(background);
        h.state_mut().open_paths(&[gif_path.to_string_lossy().into_owned(), webp_path.to_string_lossy().into_owned()]);
        settle(&mut h);
        assert!(h.state().ui.dialogs.is_empty(), "background {background}: should not prompt");
        assert!(h.state().jobs.batches.is_empty(), "background {background}: batch finishes");
        let docs = h.state().session.documents();
        assert_eq!(
            docs.iter().map(|d| (d.doc.name.as_str(), d.doc.layers.len(), d.doc.frame_animation.as_ref().map(|a| a.frames.len()))).collect::<Vec<_>>(),
            [("a.gif", 3, Some(3)), ("b.webp", 2, Some(2))],
            "background {background}"
        );
    }
}

#[test]
fn still_gif_opens_as_single_layer_without_frame_animation() {
    for background in [false, true] {
        let mut h = harness(background);
        open(&mut h, "still.gif", &gif(1));
        assert!(h.state().ui.dialogs.is_empty());
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!(doc.layers.len(), 1);
        assert!(doc.frame_animation.is_none());
    }
}
