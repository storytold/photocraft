//! #14165: Render Video writes one movie file (MOV, or H.264 MP4 where the build has the
//! encoder), not only image sequences.
#![cfg(not(target_arch = "wasm32"))]

use super::render_video_range_tests::{distinct_frames, grey};
use super::*;
use craft_media::isobmff::{self, TrackKind};
use serde_json::json;

/// Renders with `params`, keeping the files in memory: their names and contents.
fn render(s: &Session, params: Value) -> Result<Vec<(String, Vec<u8>)>> {
    let mut written = Vec::new();
    render_video_with(
        s,
        &params,
        |name, bytes| {
            written.push((name.to_owned(), bytes.to_vec()));
            Ok(())
        },
        |_, _| true,
    )?;
    Ok(written)
}

/// A written movie's video track: its sample entry's code and size, its frame rate and its
/// samples in order.
struct Movie {
    fourcc: [u8; 4],
    size: (u16, u16),
    fps: f64,
    seconds: f64,
    samples: Vec<Vec<u8>>,
}

fn movie(file: &[u8]) -> Movie {
    let mp4 = isobmff::open(file).unwrap();
    let t = mp4.track_of_kind(TrackKind::Video).unwrap();
    let track = &mp4.tracks[t];
    let entry = &track.entries[0];
    let video = entry.video.as_ref().unwrap();
    let seconds = track.duration as f64 / f64::from(track.timescale);
    Movie {
        fourcc: entry.format.0,
        size: (video.width, video.height),
        fps: track.samples.len() as f64 / seconds,
        seconds,
        samples: (0..track.samples.len()).map(|i| mp4.read_sample(file, t, i).unwrap()).collect(),
    }
}

/// The grey (0..1) at the middle of a ProRes frame, from its limited-range luma.
fn prores_grey(sample: &[u8]) -> f32 {
    let f = craft_video::prores::decode_frame(sample).unwrap();
    let code = f32::from(f.y[(f.height / 2 * f.width + f.width / 2) as usize]) / 2f32.powi(i32::from(f.bit_depth) - 8);
    (code - 16.0) / 219.0
}

#[test]
fn a_mov_holds_every_frame_at_the_timeline_rate() {
    let s = distinct_frames(10);
    let files = render(&s, json!({"format": "mov", "dir": "out"})).unwrap();
    assert_eq!(files.len(), 1, "one file, not a sequence");
    assert_eq!(files[0].0, "rv.mov");
    let m = movie(&files[0].1);
    assert_eq!(&m.fourcc, b"ap4h", "Animation High Quality is ProRes 4444");
    assert_eq!(m.size, (8, 6));
    assert_eq!(m.samples.len(), 10);
    assert!((m.fps - 30.0).abs() < 1e-9 && (m.seconds - 1.0 / 3.0).abs() < 1e-9, "10 frames at 30 fps last 0.333 s: {} fps, {} s", m.fps, m.seconds);
    for (n, sample) in m.samples.iter().enumerate() {
        let got = prores_grey(sample);
        assert!((got - grey(n)).abs() < 2.0 / 255.0, "frame {n}: grey {got} for {}", grey(n));
    }
}

#[test]
fn uncompressed_frames_hold_the_rendered_pixels() {
    let s = distinct_frames(5);
    let files = render(&s, json!({"format": "mov", "preset": "uncompressed"})).unwrap();
    let m = movie(&files[0].1);
    assert_eq!(&m.fourcc, b"raw ");
    assert_eq!(m.samples.len(), 5);
    for (n, sample) in m.samples.iter().enumerate() {
        let v = (grey(n) * 255.0).round() as u8;
        assert_eq!(sample.len(), 8 * 3 * 6);
        assert!(sample.iter().all(|&b| b == v), "frame {n} is grey {v} throughout");
    }
}

#[test]
fn the_range_size_and_rate_shape_the_movie() {
    let s = distinct_frames(30);
    let files = render(&s, json!({"format": "mov", "preset": "uncompressed", "range": {"start": 10, "end": 19}, "fps": 15, "width": 4, "height": 3})).unwrap();
    let m = movie(&files[0].1);
    assert_eq!(m.size, (4, 3));
    assert_eq!(m.samples.len(), 5, "10 frames at 30 fps are 5 at 15");
    assert!((m.fps - 15.0).abs() < 1e-9);
    for (k, sample) in m.samples.iter().enumerate() {
        let v = (grey(10 + 2 * k) * 255.0).round() as u8;
        assert_eq!(sample[0], v, "output frame {k} shows timeline frame {}", 10 + 2 * k);
    }
}

/// A session holding a one-frame CMYK document tagged with its own profile, one ink throughout;
/// with that ink in 8-bit RGB as the document shows it and as the built-in coated CMYK would.
fn cmyk_session() -> (Session, [u8; 3], [u8; 3]) {
    use photocraft_color::convert::{cmyk_to_rgb, with_cmyk_space};
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    let mut doc = Document::new("cmyk", photocraft_doc::Size::new(4, 2), ColorMode::Cmyk, SampleType::U16);
    let profile = craft_cms::synth::cmyk_profile(&craft_cms::synth::CmykParams {
        description: "Movie Test CMYK".into(),
        tvi: [0.26, 0.26, 0.26, 0.3],
        grid_a2b: 5,
        grid_b2a: 9,
        ..Default::default()
    })
    .unwrap();
    doc.icc_profile = Some(profile.to_bytes());
    let ink = [0.6, 0.1, 0.3, 0.2];
    let mut bg = Surface::new(PixelFormat::new(ColorMode::Cmyk, SampleType::U16, false));
    bg.fill_rect(Rect::from_xywh(0, 0, 4, 2), &ink);
    doc.layers.push(Layer::new("Background", LayerContent::Raster(bg)));
    doc.timeline = Some(Timeline::new(1, 30.0));
    let space = photocraft_compose::cmyk_space(&doc);
    assert!(space.is_some(), "the fixture is not the built-in profile");
    let shown = with_cmyk_space(space.as_ref(), || cmyk_to_rgb(ink)).map(|c| (c * 255.0).round() as u8);
    let builtin = cmyk_to_rgb(ink).map(|c| (c * 255.0).round() as u8);
    assert!(shown.iter().zip(builtin).any(|(a, b)| a.abs_diff(b) > 3), "the profiles tell the inks apart");
    let mut s = crate::session();
    s.add_document(doc, None);
    (s, shown, builtin)
}

/// A CMYK document tagged with its own profile is written as it is shown: its inks read through
/// that profile, not the built-in coated CMYK.
#[test]
fn a_cmyk_movie_reads_the_inks_through_the_documents_profile() {
    let (s, shown, builtin) = cmyk_session();
    let files = render(&s, json!({"format": "mov", "preset": "uncompressed"})).unwrap();
    let m = movie(&files[0].1);
    let got = &m.samples[0][..3];
    assert!(got.iter().zip(shown).all(|(a, b)| a.abs_diff(b) <= 1), "{got:?} for {shown:?}, not the built-in {builtin:?}");
}

/// eliets2's review of #16727: an animated GIF of the same CMYK document reads its inks through
/// the document's profile too, so it shows the colours the movie does.
#[test]
fn a_cmyk_gif_reads_the_inks_through_the_documents_profile() {
    let (s, shown, builtin) = cmyk_session();
    let files = render(&s, json!({"format": "gif"})).unwrap();
    let mut got = Vec::new();
    photocraft_io::import_gif_frames("cmyk.gif", &files[0].1, &mut |doc, _| {
        let px = photocraft_compose::flatten_to_surface(&doc, doc.pixel_format(), None).pixel(1, 1);
        got.push([0, 1, 2].map(|c| (px[c] * 255.0).round() as u8));
        Ok(())
    })
    .unwrap();
    assert_eq!(got.len(), 1);
    assert!(got[0].iter().zip(shown).all(|(a, b)| a.abs_diff(b) <= 1), "{:?} for {shown:?}, not the built-in {builtin:?}", got[0]);
}

/// eliets2's review of #16727: a loaded timeline faster than a movie can store is refused, not
/// written at some other rate.
#[test]
fn a_timeline_too_fast_for_a_movie_is_refused() {
    let mut s = distinct_frames(2);
    let mut doc = (*s.active().unwrap().doc).clone();
    doc.timeline.as_mut().unwrap().fps = 1e10;
    {
        let st = s.active_mut().unwrap();
        *st.doc_mut() = std::sync::Arc::new(doc);
        st.revision += 1;
    }
    let err = render(&s, json!({"format": "mov"})).expect_err("1e10 fps is refused").to_string();
    assert!(err.contains("frames a second"), "{err}");
}

#[test]
fn bad_movie_params_are_refused_and_write_nothing() {
    let s = distinct_frames(3);
    for params in [
        json!({"format": "mov", "preset": "nope"}),
        json!({"format": "mov", "preset": 5}),
        json!({"format": "mp4", "preset": "animationHigh"}),
        json!({"format": "mp4", "preset": "mediumQuality"}),
    ] {
        let mut written = 0;
        let err = render_video_with(
            &s,
            &params,
            |_, _| {
                written += 1;
                Ok(())
            },
            |_, _| true,
        );
        assert!(err.is_err() && written == 0, "{params} is refused before anything is written");
    }
    // Without a timeline there is no movie to write.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    let err = render(&s, json!({"format": "mov"})).unwrap_err().to_string();
    assert!(err.contains("timeline"), "{err}");
}

#[test]
fn a_cancelled_movie_fails() {
    let s = distinct_frames(6);
    let mut written = 0;
    let midway = render_video_with(
        &s,
        &json!({"format": "mov"}),
        |_, _| {
            written += 1;
            Ok(())
        },
        |done, _| done < 3,
    );
    assert!(midway.is_err() && written == 0, "cancelled midway, nothing is written");
    // The final report follows the write (total means the file exists): cancelled there, the
    // render still fails, so the caller discards the file, as it does an image sequence's.
    let r = render_video_with(
        &s,
        &json!({"format": "mov"}),
        |_, _| {
            written += 1;
            Ok(())
        },
        |done, total| done < total,
    );
    assert!(r.is_err() && written == 1);
}

/// H.264 is written only by builds with the encoder; the others say why, and write nothing.
#[test]
fn h264_movies_need_the_encoder_in_the_build() {
    let s = distinct_frames(10);
    if photocraft_io::movie_out::MovieCodec::H264.available() {
        let files = render(&s, json!({"format": "mp4"})).unwrap();
        assert_eq!(files[0].0, "rv.mp4");
        let m = movie(&files[0].1);
        assert_eq!(&m.fourcc, b"avc1");
        assert_eq!(m.samples.len(), 10);
        assert!((m.seconds - 1.0 / 3.0).abs() < 1e-9);
    } else {
        let err = render(&s, json!({"format": "mp4"})).unwrap_err().to_string();
        assert!(err.contains("H.264") && err.contains("#14165"), "{err}");
    }
}
