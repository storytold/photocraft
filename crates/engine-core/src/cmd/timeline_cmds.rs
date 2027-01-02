//! Window › Timeline: create and drive the document timeline (playhead over N frames at a frame
//! rate). Navigation doesn't add history steps. Video layers (Layer › Video Layers, added later)
//! read `current` to show their frame. Headless and scriptable so agents can render frame ranges.

use std::sync::Arc;

use photocraft_doc::{ColorMode, Timeline};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// Longest timeline, in frames: every frame becomes a surface in a new video layer and a file in
/// Render Video, so `duration` is capped well before it can exhaust memory or overflow (#1009).
pub(crate) const MAX_DURATION: usize = 1_000_000;
/// Highest frame rate; larger values only come from mistakes and become `inf` as `f32` (#1009).
const MAX_FPS: f32 = 1000.0;

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document".into())
}

/// A timeline gives every layer a track, and documents in these modes hold no layers (#32230).
fn can_create(s: &Session) -> std::result::Result<(), String> {
    match s.active().ok_or("no document")?.doc.mode {
        ColorMode::Indexed => Err("Create Video Timeline is unavailable in Indexed Color mode".into()),
        ColorMode::Bitmap => Err("Create Video Timeline is unavailable in Bitmap mode".into()),
        _ => Ok(()),
    }
}

fn has_timeline(s: &Session) -> std::result::Result<(), String> {
    match s.active() {
        Some(d) if d.doc.timeline.is_some() => Ok(()),
        Some(_) => Err("no timeline (create one first)".into()),
        None => Err("no document".into()),
    }
}

/// Mutate the document timeline without a history step (navigation / metadata).
fn with_timeline(s: &mut Session, f: impl FnOnce(&mut Option<Timeline>)) -> Result<Value> {
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let generation = photocraft_raster::spill::read_error_generation();
    let mut doc = (*st.doc).clone();
    crate::video_cmds::store(&mut doc);
    f(&mut doc.timeline);
    if let Some(t) = &mut doc.timeline {
        t.clamp();
    }
    crate::video_cmds::sync(&mut doc);
    // Storing and syncing video frames bypasses edit_with: apply the same scratch guard.
    photocraft_raster::spill::check_since(generation).and_then(|()| doc.scratch_health()).map_err(EngineError::Other)?;
    *st.doc_mut() = Arc::new(doc);
    st.revision += 1;
    st.record_unknown_damage();
    info(s)
}

fn bad(cmd: &str, msg: String) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg }
}

/// The optional `duration` param, rejected unless it's a whole number in `1..=MAX_DURATION`.
/// Before #1009 any `u64` was kept and stepping panicked on it.
fn duration_param(cmd: &str, p: &Value) -> Result<Option<usize>> {
    let Some(v) = p.get("duration").filter(|v| !v.is_null()) else { return Ok(None) };
    v.as_u64()
        .and_then(|d| usize::try_from(d).ok())
        .filter(|d| (1..=MAX_DURATION).contains(d))
        .map(Some)
        .ok_or_else(|| bad(cmd, format!("`duration` must be a whole number of frames from 1 to {MAX_DURATION}, got {v}")))
}

/// The optional `fps` param, rejected unless it's a finite number in `(0, MAX_FPS]` (#1009).
pub(crate) fn fps_param(cmd: &str, p: &Value) -> Result<Option<f32>> {
    let Some(v) = p.get("fps").filter(|v| !v.is_null()) else { return Ok(None) };
    v.as_f64()
        .filter(|f| f.is_finite() && *f > 0.0 && *f <= f64::from(MAX_FPS))
        .map(|f| f as f32)
        // A rate too small for `f32` becomes 0, which is no rate.
        .filter(|f| *f > 0.0)
        .map(Some)
        .ok_or_else(|| bad(cmd, format!("`fps` must be a number above 0 and at most {MAX_FPS}, got {v}")))
}

/// The length in frames of a timeline created without a `duration`: 5 seconds at the default 30 fps (#32228).
pub(crate) const DEFAULT_DURATION: usize = 150;

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    // A new timeline lasts 5 seconds at 30 fps, as in the reference application (#32228).
    let duration = duration_param("timeline.create", p)?.unwrap_or(DEFAULT_DURATION);
    let fps = fps_param("timeline.create", p)?.unwrap_or(30.0);
    with_timeline(s, |t| *t = Some(Timeline::new(duration, fps)))
}

fn delete(s: &mut Session) -> Result<Value> {
    with_timeline(s, |t| *t = None)
}

fn set_frame(s: &mut Session, p: &Value) -> Result<Value> {
    let f =
        p.get("frame").and_then(Value::as_u64).ok_or_else(|| EngineError::BadParams { cmd: "timeline.setFrame".into(), msg: "need `frame`".into() })? as usize;
    with_timeline(s, |t| {
        if let Some(t) = t {
            t.current = f;
        }
    })
}

fn step(s: &mut Session, delta: i64) -> Result<Value> {
    with_timeline(s, |t| {
        if let Some(t) = t {
            t.step(delta);
        }
    })
}

fn first_frame(s: &mut Session) -> Result<Value> {
    with_timeline(s, |t| {
        if let Some(t) = t {
            t.current = 0;
        }
    })
}

fn last_frame(s: &mut Session) -> Result<Value> {
    with_timeline(s, |t| {
        if let Some(t) = t {
            t.current = t.duration.saturating_sub(1);
        }
    })
}

/// The optional `frame` param of the work-area commands: a whole number from 0, `None` when it is
/// left out or `null`. A frame past the timeline's end is not an error: `Timeline::clamp` brings
/// the work area back inside, as `timeline.setFrame` brings the playhead back.
fn frame_param(cmd: &str, p: &Value) -> Result<Option<usize>> {
    let Some(v) = p.get("frame").filter(|v| !v.is_null()) else { return Ok(None) };
    v.as_u64()
        .map(|f| Some(usize::try_from(f).unwrap_or(usize::MAX)))
        .ok_or_else(|| bad(cmd, format!("`frame` must be a whole number of frames from 0, got {v}")))
}

/// Start the work area on a frame, the playhead's when none is named. The end stays where it is
/// unless the start reaches it: `Timeline::clamp` then puts the end one frame after the start.
fn set_work_start(s: &mut Session, p: &Value) -> Result<Value> {
    let frame = frame_param("timeline.setWorkAreaStart", p)?;
    with_timeline(s, |t| {
        if let Some(t) = t {
            t.work_start = frame.unwrap_or(t.current);
        }
    })
}

/// End the work area on a frame, the playhead's when none is named: that frame is the last one
/// inside (`workEnd` is the frame after it). The start stays where it is unless it lies after
/// that frame, and then moves onto it.
fn set_work_end(s: &mut Session, p: &Value) -> Result<Value> {
    let frame = frame_param("timeline.setWorkAreaEnd", p)?;
    with_timeline(s, |t| {
        if let Some(t) = t {
            let last = frame.unwrap_or(t.current);
            t.work_end = last.saturating_add(1);
            // `Timeline::clamp` keeps the start and pushes the end after it, so the start gives way here.
            t.work_start = t.work_start.min(last);
        }
    })
}

fn reset_work_area(s: &mut Session) -> Result<Value> {
    with_timeline(s, |t| {
        if let Some(t) = t {
            t.work_start = 0;
            t.work_end = t.duration;
        }
    })
}

fn set_props(s: &mut Session, p: &Value) -> Result<Value> {
    let fps = fps_param("timeline.setProps", p)?;
    let duration = duration_param("timeline.setProps", p)?;
    // A video layer holds one frame per timeline frame and is not retimed: fewer timeline frames
    // would put its last ones out of reach, so the frame count stays.
    // Read from the layer stack, not the track list, which leaves out a locked bottom layer.
    let has_video = s.active().is_some_and(|d| any_video(&d.doc.layers));
    // The rate the timeline already has, alone in the call, changes nothing: no revision, no clamp.
    let current_fps = s.active().and_then(|d| d.doc.timeline.as_ref()).map(|t| t.fps);
    let same_rate_only = fps.is_some()
        && fps == current_fps
        && duration.is_none()
        && p.get("workStart").and_then(Value::as_u64).is_none()
        && p.get("workEnd").and_then(Value::as_u64).is_none();
    if same_rate_only {
        return info(s);
    }
    let apply = |t: &mut Timeline| {
        if let Some(fps) = fps {
            // A new rate keeps the length in seconds, so the frame count follows it (#32231); a
            // `duration` in the same call is that count, and an unusable stored rate has no length.
            if duration.is_none() && !has_video && fps != t.fps && t.fps.is_finite() && t.fps > 0.0 {
                let frames = (t.duration as f64 * f64::from(fps) / f64::from(t.fps)).round();
                let d = (frames as usize).clamp(1, MAX_DURATION);
                // Only a work area over the whole timeline follows; a narrowed one keeps its frames.
                if t.work_start == 0 && t.work_end >= t.duration {
                    t.work_end = d;
                }
                t.duration = d;
            }
            t.fps = fps;
        }
        if let Some(d) = duration {
            // A work area that reached the old end follows the new one, as in
            // `video_cmds::grow_duration` (#4170); a shrink is left to `Timeline::clamp`.
            if t.work_end >= t.duration {
                t.work_end = d;
            }
            t.duration = d;
        }
        if let Some(ws) = p.get("workStart").and_then(Value::as_u64) {
            t.work_start = ws as usize;
        }
        if let Some(we) = p.get("workEnd").and_then(Value::as_u64) {
            t.work_end = we as usize;
        }
    };
    // Reframing the timeline is a history step; a length or work area change is not, as before.
    let reframes = fps.is_some_and(|f| s.active().and_then(|d| d.doc.timeline.as_ref()).is_some_and(|t| t.fps != f));
    if !reframes {
        return with_timeline(s, |t| {
            if let Some(t) = t {
                apply(t);
            }
        });
    }
    s.edit("Set Timeline Frame Rate", |doc, _| {
        crate::video_cmds::store(doc);
        if let Some(t) = &mut doc.timeline {
            apply(t);
            t.clamp();
        }
        crate::video_cmds::sync(doc);
        Ok(())
    })?;
    info(s)
}

/// Whether any layer, in a group or not, is a video layer.
fn any_video(layers: &[photocraft_doc::Layer]) -> bool {
    layers.iter().any(|l| l.video.is_some() || l.children().is_some_and(any_video))
}

fn info(s: &mut Session) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    Ok(match &st.doc.timeline {
        Some(t) => {
            json!({"timeline": {"fps": t.fps, "duration": t.duration, "current": t.current, "workStart": t.work_start, "workEnd": t.work_end, "time": t.time(), "tracks": tracks(&st.doc)}})
        }
        None => json!({"timeline": null}),
    })
}

/// The timeline's tracks top to bottom, as the panel lists them: a video track per layer (the
/// Background left out) with its clip, then the empty audio track.
fn tracks(doc: &photocraft_doc::Document) -> Vec<Value> {
    let video = photocraft_doc::layer_tracks(doc)
        .into_iter()
        .map(|t| json!({"kind": "video", "name": t.name, "layer": t.layer.0, "clip": {"start": t.clip_start, "length": t.clip_len}}));
    video.chain([json!({"kind": "audio", "name": AUDIO_TRACK, "layer": null, "clip": null})]).collect()
}

/// The name of the timeline's audio track, which holds no clips.
const AUDIO_TRACK: &str = "Audio Track";

macro_rules! spec {
    ($id:expr, $label:expr, $params:expr, $en:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[], shortcut: None, params: $params, enabled: $en, journal: false, run: $run }
    };
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!("timeline.create", "Create Video Timeline", r#"{duration?:150, fps?:30} → {timeline}"#, can_create, |s, p| create(s, p)),
        spec!("timeline.delete", "Delete Timeline", "{} → {timeline:null}", has_timeline, |s, _| delete(s)),
        spec!("timeline.setFrame", "Go to Frame", r#"{frame} → {timeline}"#, has_timeline, |s, p| set_frame(s, p)),
        spec!("timeline.nextFrame", "Next Frame", "{} → {timeline}", has_timeline, |s, _| step(s, 1)),
        spec!("timeline.previousFrame", "Previous Frame", "{} → {timeline}", has_timeline, |s, _| step(s, -1)),
        spec!("timeline.firstFrame", "Go to First Frame", "{} → {timeline}", has_timeline, |s, _| first_frame(s)),
        spec!("timeline.lastFrame", "Go to Last Frame", "{} → {timeline}", has_timeline, |s, _| last_frame(s)),
        spec!("timeline.back10Frames", "Go Back 10 Frames", "{} → {timeline}", has_timeline, |s, _| step(s, -10)),
        spec!("timeline.forward10Frames", "Go Forward 10 Frames", "{} → {timeline}", has_timeline, |s, _| step(s, 10)),
        spec!("timeline.setProps", "Timeline Settings", r#"{fps?, duration?, workStart?, workEnd?} → {timeline}"#, has_timeline, |s, p| set_props(s, p)),
        spec!(
            "timeline.setWorkAreaStart",
            "Set Work Area Start",
            r#"{"frame":int? (the first timeline frame inside the work area, from 0; default: the playhead's)} → {timeline}"#,
            has_timeline,
            |s, p| set_work_start(s, p)
        ),
        spec!(
            "timeline.setWorkAreaEnd",
            "Set Work Area End",
            r#"{"frame":int? (the last timeline frame inside the work area, from 0; default: the playhead's)} → {timeline}"#,
            has_timeline,
            |s, p| set_work_end(s, p)
        ),
        spec!("timeline.resetWorkArea", "Reset Work Area", "{} → {timeline}", has_timeline, |s, _| reset_work_area(s)),
        spec!("timeline.info", "Timeline Info", "{} → {timeline:{…, tracks:[{kind, name, layer, clip:{start, length}}]}}", has_doc, |s, _| info(s)),
    ]
}

#[cfg(test)]
#[path = "timeline_default_length_tests.rs"]
mod default_length_tests;

#[cfg(test)]
#[path = "timeline_layer_tracks_tests.rs"]
mod layer_tracks_tests;
#[cfg(test)]
#[path = "timeline_modes_tests.rs"]
mod modes_tests;

#[cfg(test)]
#[path = "timeline_frame_rate_tests.rs"]
mod frame_rate_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_navigate_delete() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
        assert_eq!(s.execute("timeline.info", json!({})).unwrap()["timeline"], Value::Null);
        let r = s.execute("timeline.create", json!({"duration": 24, "fps": 24.0})).unwrap();
        assert_eq!(r["timeline"]["duration"], 24);
        assert_eq!(r["timeline"]["current"], 0);
        // Navigate.
        s.execute("timeline.setFrame", json!({"frame": 10})).unwrap();
        s.execute("timeline.nextFrame", json!({})).unwrap();
        assert_eq!(s.execute("timeline.info", json!({})).unwrap()["timeline"]["current"], 11);
        s.execute("timeline.previousFrame", json!({})).unwrap();
        assert_eq!(s.execute("timeline.info", json!({})).unwrap()["timeline"]["current"], 10);
        // Clamp beyond the end.
        let r = s.execute("timeline.setFrame", json!({"frame": 999})).unwrap();
        assert_eq!(r["timeline"]["current"], 23);
        // Props.
        s.execute("timeline.setProps", json!({"fps": 30.0})).unwrap();
        assert_eq!(s.execute("timeline.info", json!({})).unwrap()["timeline"]["fps"], 30.0);
        // Delete.
        s.execute("timeline.delete", json!({})).unwrap();
        assert_eq!(s.execute("timeline.info", json!({})).unwrap()["timeline"], Value::Null);
    }

    /// The document's timeline, revision and history depth, to show a rejected command changed nothing.
    fn snapshot(s: &Session) -> (Option<Timeline>, u64, usize) {
        let st = s.active().unwrap();
        (st.doc.timeline.clone(), st.revision, st.history.past_len())
    }

    fn current(s: &mut Session) -> Value {
        s.execute("timeline.info", json!({})).unwrap()["timeline"]["current"].clone()
    }

    /// #1009: `timeline.create` kept any `duration` (even `u64::MAX`) and `fps`, and stepping then
    /// panicked in `i64::clamp`. Bad values are now rejected before anything changes.
    #[test]
    fn create_rejects_out_of_range_params() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute("timeline.create", json!({"duration": 24, "fps": 24.0})).unwrap();
        s.execute("timeline.setFrame", json!({"frame": 5})).unwrap();
        let before = snapshot(&s);
        let too_long = MAX_DURATION as u64 + 1;
        for p in [
            json!({"duration": 0}),
            json!({"duration": u64::MAX}),
            json!({"duration": i64::MAX as u64 + 1}),
            json!({"duration": too_long}),
            json!({"duration": -1}),
            json!({"duration": 2.5}),
            json!({"duration": "24"}),
            json!({"fps": 0.0}),
            json!({"fps": -24.0}),
            json!({"fps": MAX_FPS as f64 + 1.0}),
            json!({"fps": 1e300}),
            json!({"fps": "fast"}),
        ] {
            let e = s.execute("timeline.create", p.clone()).expect_err(&format!("{p} must be rejected"));
            assert!(matches!(e, EngineError::BadParams { .. }), "{p}: {e}");
            assert_eq!(snapshot(&s), before, "{p}: nothing changes");
        }
        // The issue's repro: stepping still works on the surviving timeline.
        s.execute("timeline.nextFrame", json!({})).unwrap();
        assert_eq!(current(&mut s), 6);
        s.execute("timeline.previousFrame", json!({})).unwrap();
        assert_eq!(current(&mut s), 5);
        // Control: the largest accepted values still create a timeline that steps at both ends.
        let r = s.execute("timeline.create", json!({"duration": MAX_DURATION, "fps": MAX_FPS as f64})).unwrap();
        assert_eq!(r["timeline"]["duration"], MAX_DURATION);
        s.execute("timeline.previousFrame", json!({})).unwrap();
        assert_eq!(current(&mut s), 0);
        s.execute("timeline.setFrame", json!({"frame": MAX_DURATION})).unwrap();
        s.execute("timeline.nextFrame", json!({})).unwrap();
        assert_eq!(current(&mut s), MAX_DURATION - 1);
        // Control: `null` means "use the default", as before.
        let r = s.execute("timeline.create", json!({"duration": null, "fps": null})).unwrap();
        assert_eq!((r["timeline"]["duration"].as_u64(), r["timeline"]["fps"].as_f64()), (Some(150), Some(30.0)));
    }

    /// #1009: `timeline.setProps` could store the same out-of-range `duration` and `fps`.
    #[test]
    fn set_props_rejects_out_of_range_params() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute("timeline.create", json!({"duration": 24, "fps": 24.0})).unwrap();
        let before = snapshot(&s);
        for p in [
            json!({"duration": 0}),
            json!({"duration": u64::MAX}),
            json!({"fps": 0.0}),
            json!({"fps": -1.0}),
            json!({"fps": 1e-50}),
            json!({"fps": 30.0, "duration": 0}),
        ] {
            let e = s.execute("timeline.setProps", p.clone()).expect_err(&format!("{p} must be rejected"));
            assert!(matches!(e, EngineError::BadParams { .. }), "{p}: {e}");
            assert_eq!(snapshot(&s), before, "{p}: nothing changes");
        }
        s.execute("timeline.nextFrame", json!({})).unwrap();
        assert_eq!(current(&mut s), 1);
    }

    /// A longer `duration` moves a work area that reached the old end to the new end, like
    /// `video_cmds::grow_duration` (#4170); a narrowed one and an explicit `workEnd` stay put.
    #[test]
    fn set_props_longer_duration_moves_full_work_area() {
        let work = |r: &Value| (r["timeline"]["workStart"].as_u64(), r["timeline"]["workEnd"].as_u64());
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute("timeline.create", json!({"duration": 30})).unwrap();
        let r = s.execute("timeline.setProps", json!({"duration": 60})).unwrap();
        assert_eq!(work(&r), (Some(0), Some(60)), "the full work area follows the new end");
        let r = s.execute("timeline.setProps", json!({"duration": 90, "workEnd": 45})).unwrap();
        assert_eq!(work(&r), (Some(0), Some(45)), "an explicit workEnd wins");
        s.execute("timeline.setProps", json!({"workStart": 2, "workEnd": 10})).unwrap();
        let r = s.execute("timeline.setProps", json!({"duration": 120})).unwrap();
        assert_eq!(work(&r), (Some(2), Some(10)), "a narrowed work area stays put");
    }

    /// #1009: a timeline stored with `duration` 0 or `u64::MAX` (an old or hand-edited file) steps
    /// without panicking and lands on a valid frame.
    #[test]
    fn step_is_safe_on_any_stored_timeline() {
        for duration in [0, 1, usize::MAX] {
            for current in [0, usize::MAX] {
                for (cmd, delta) in [("timeline.nextFrame", 1i64), ("timeline.previousFrame", -1)] {
                    let mut s = crate::session();
                    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
                    let st = s.active_mut().unwrap();
                    let mut doc = (*st.doc).clone();
                    doc.timeline = Some(Timeline { fps: f32::NAN, duration, current, work_start: usize::MAX, work_end: 0 });
                    *st.doc_mut() = Arc::new(doc);
                    let r = s.execute(cmd, json!({})).unwrap_or_else(|e| panic!("{cmd} d={duration} c={current}: {e}"));
                    let t = &r["timeline"];
                    let d = t["duration"].as_u64().unwrap();
                    let c = t["current"].as_u64().unwrap();
                    assert!(d >= 1 && c < d, "{cmd} d={duration} c={current}: {t}");
                    if duration == usize::MAX && current == 0 {
                        assert_eq!(c, if delta > 0 { 1 } else { 0 });
                    }
                }
            }
        }
    }

    #[test]
    fn navigation_without_timeline_errors() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        assert!(s.execute("timeline.setFrame", json!({"frame": 1})).is_err());
    }

    /// Without a timeline only `timeline.create` and `timeline.info` can run. Every other command of the table is
    /// refused, without a document too: it would find nothing to change and answer `{timeline: null}` as if it had
    /// worked.
    #[test]
    fn only_create_and_info_run_without_a_timeline() {
        for spec in specs() {
            if matches!(spec.id, "timeline.create" | "timeline.info") {
                continue;
            }
            let mut s = crate::session();
            let e = s.execute(spec.id, json!({})).expect_err(spec.id);
            assert!(matches!(e, EngineError::Disabled(..)), "{}: no document: {e}", spec.id);
            s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            let before = snapshot(&s);
            let e = s.execute(spec.id, json!({})).expect_err(spec.id);
            assert!(matches!(e, EngineError::Disabled(..)), "{}: no timeline: {e}", spec.id);
            assert_eq!(snapshot(&s), before, "{}: nothing changes", spec.id);
        }
    }

    /// A 24-frame timeline whose work area is frames 4 to 11.
    fn narrowed_work_area() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute("timeline.create", json!({"duration": 24})).unwrap();
        s.execute("timeline.setProps", json!({"workStart": 4, "workEnd": 12})).unwrap();
        s
    }

    fn work_area(r: &Value) -> (u64, u64) {
        (r["timeline"]["workStart"].as_u64().unwrap(), r["timeline"]["workEnd"].as_u64().unwrap())
    }

    /// Without `frame` an edge goes to the playhead, and the playhead's frame is inside the area either way: the end
    /// is stored as the frame after it. Inside the area the other edge stays where it is.
    #[test]
    fn a_work_area_edge_without_a_frame_goes_to_the_playhead_whose_frame_stays_inside() {
        let mut s = narrowed_work_area();
        s.execute("timeline.setFrame", json!({"frame": 6})).unwrap();
        assert_eq!(work_area(&s.execute("timeline.setWorkAreaStart", json!({})).unwrap()), (6, 12), "the area starts on the playhead's frame");
        s.execute("timeline.setFrame", json!({"frame": 9})).unwrap();
        assert_eq!(work_area(&s.execute("timeline.setWorkAreaEnd", json!({})).unwrap()), (6, 10), "frame 9 is the last one inside");
    }

    /// The work area always holds a frame, so an edge set past the other one takes that one along: a start on or
    /// after the end puts the end after it, and an end before the start brings the start onto its frame.
    #[test]
    fn a_work_area_edge_set_past_the_other_edge_moves_both() {
        let mut s = narrowed_work_area();
        // The frame the area stops before is the first one a start can no longer leave the end behind.
        let (start, end) = work_area(&s.execute("timeline.setWorkAreaStart", json!({"frame": 12})).unwrap());
        assert!(start == 12 && end > start, "the end follows the start: {start}..{end}");
        let (start, end) = work_area(&s.execute("timeline.setWorkAreaEnd", json!({"frame": 2})).unwrap());
        assert!(start <= 2 && end == 3, "the start gives way to the end: {start}..{end}");
    }

    /// A frame past the timeline's end is taken as its last frame, as `timeline.setFrame` takes it, up to the
    /// largest number a request can carry.
    #[test]
    fn a_work_area_edge_past_the_timeline_s_end_lands_on_its_last_frame() {
        for frame in [24, u64::MAX] {
            let mut s = narrowed_work_area();
            let (start, end) = work_area(&s.execute("timeline.setWorkAreaEnd", json!({"frame": frame})).unwrap());
            assert_eq!((start, end), (4, 24), "{frame}: the area ends with the timeline and keeps its start");
            let (start, end) = work_area(&s.execute("timeline.setWorkAreaStart", json!({"frame": frame})).unwrap());
            assert_eq!((start, end), (23, 24), "{frame}: the area is the last frame");
        }
    }

    /// #1009's sweep for the navigation and work-area commands: on a timeline stored with `duration` 0 or
    /// `usize::MAX`, a playhead past the end and an inverted work area, each one answers with the playhead and a
    /// work area of at least one frame on the timeline.
    #[test]
    fn navigation_and_work_area_commands_are_safe_on_any_stored_timeline() {
        const COMMANDS: [&str; 7] = [
            "timeline.firstFrame",
            "timeline.lastFrame",
            "timeline.back10Frames",
            "timeline.forward10Frames",
            "timeline.setWorkAreaStart",
            "timeline.setWorkAreaEnd",
            "timeline.resetWorkArea",
        ];
        // One session for every case: each case stores its own timeline over the one the case before left.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        for duration in [0, 1, usize::MAX] {
            for current in [0, usize::MAX] {
                for cmd in COMMANDS {
                    let st = s.active_mut().unwrap();
                    let mut doc = (*st.doc).clone();
                    doc.timeline = Some(Timeline { fps: f32::NAN, duration, current, work_start: usize::MAX, work_end: 0 });
                    *st.doc_mut() = Arc::new(doc);
                    let r = s.execute(cmd, json!({})).unwrap_or_else(|e| panic!("{cmd} d={duration} c={current}: {e}"));
                    let t = &r["timeline"];
                    let [d, c, start, end] = ["duration", "current", "workStart", "workEnd"].map(|key| t[key].as_u64().unwrap());
                    assert!(d >= 1 && c < d && start < end && end <= d, "{cmd} d={duration} c={current}: {t}");
                }
            }
        }
    }
}
