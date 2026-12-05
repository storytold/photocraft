use super::{Path, SessionFile, VIDEO_MAX_SIDE};

/// Short-side cap of a resolution preset. `original` keeps the old long-side cap in [`VIDEO_MAX_SIDE`].
/// The artboard's own ratio is never changed and the source is never enlarged.
pub(super) fn short_side_cap(resolution: &str) -> Option<u32> {
    match resolution {
        "720" => Some(720),
        "1080" => Some(1080),
        "1440" => Some(1440),
        _ => None,
    }
}

/// The video frame size: the artboard fitted to `resolution`, never enlarged, even sides (H.264
/// 4:2:0 needs them). The even minimum is the export canvas only: encoded frames keep the source
/// size (`shrunk` never enlarges), and the ffmpeg fit pads a one-pixel side rather than scaling it.
pub(super) fn video_size((w, h): (u32, u32), resolution: &str) -> (u32, u32) {
    let w = w.max(1);
    let h = h.max(1);
    let mut scale = (f64::from(VIDEO_MAX_SIDE) / f64::from(w.max(h))).min(1.0);
    if let Some(cap) = short_side_cap(resolution) {
        scale = scale.min(f64::from(cap) / f64::from(w.min(h)));
    }
    let even = |v: u32| ((f64::from(v) * scale).round() as u32 / 2 * 2).max(2);
    (even(w), even(h))
}

/// Everything the two ffmpeg runs need. Copied out of the session before the worker starts.
#[derive(Clone, Copy)]
pub(super) struct ExportOptions {
    pub(super) frames: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) playback_fps: u32,
    pub(super) target_seconds: f32,
    pub(super) hold_seconds: f32,
    pub(super) preview_seconds: f32,
    pub(super) crf: u32,
}

impl ExportOptions {
    pub(super) fn last_frame(&self) -> String {
        format!("frame_{:06}.jpg", self.frames)
    }

    pub(super) fn sped_name(&self) -> String {
        if self.target_seconds < 1.0 { "sped_up_natural.mp4".to_string() } else { format!("sped_up_{}s.mp4", self.target_seconds.round() as u32) }
    }
}

/// The two runs: the full clip at playback FPS and the whole session fitted to the target length.
/// A preview of the finished frame is prepended and the final frame is held, both via ffmpeg filters.
pub(super) fn ffmpeg_jobs(opts: ExportOptions, out_folder: &Path, mode: &str) -> Vec<(String, Vec<String>)> {
    let fit = format!(
        "scale='min(iw,{})':'min(ih,{})':force_original_aspect_ratio=decrease,pad={}:{}:(ow-iw)/2:(oh-ih)/2:white,setsar=1",
        opts.width, opts.height, opts.width, opts.height
    );
    let hold = opts.hold_seconds.max(0.0);
    let preview = opts.preview_seconds.max(0.0);
    // Never play slower than the playback FPS: that would duplicate frames and stretch a short
    // drawing into a long, choppy slideshow. A target length can only speed the frames up.
    let sped_rate = (f64::from(opts.frames) / f64::from(opts.target_seconds.max(0.1))).max(f64::from(opts.playback_fps));
    let playback = opts.playback_fps.max(1).to_string();
    let preview_len = format!("{preview:.3}");
    let hold_len = format!("{hold:.3}");
    let last = opts.last_frame();
    let job = |rate: String, pts_rate: f64, extra: Vec<String>, out: &str| {
        let mut args: Vec<String> = ["-y", "-hide_banner", "-loglevel", "error", "-xerror"].iter().map(|s| s.to_string()).collect();
        let mut next_input = 0;
        if preview > 0.0 {
            // `-framerate` gives the still's frame a duration even when `-t` yields one frame,
            // so concat keeps the preview interval (1 FPS with a one-second preview lasts 1 s).
            args.extend(["-loop", "1", "-framerate", &playback, "-t", &preview_len, "-i", &last].iter().map(|s| s.to_string()));
            next_input += 1;
        }
        let main = next_input;
        // The main sequence needs its own rate; a leading -framerate would apply to the preview input.
        // Start at 1: frame_000000.jpg is not part of our sequence and must not shift the numbering.
        args.extend(["-framerate", &rate, "-start_number", "1", "-i", "frame_%06d.jpg"].iter().map(|s| s.to_string()));
        next_input += 1;
        // `tpad` after `concat` silently emits no extra frames, so the hold is a third explicit
        // input of the same finished frame.
        let tail = (preview > 0.0 && hold > 0.0).then_some(next_input);
        if tail.is_some() {
            args.extend(["-loop", "1", "-framerate", &playback, "-t", &hold_len, "-i", &last].iter().map(|s| s.to_string()));
        }
        if preview > 0.0 {
            // Scale each stream before concat (the finished still is full size, frames are fitted),
            // and give the stills playback-FPS spacing while the frames use the export rate.
            let still_pts = format!("N/({:.3}*TB)", f64::from(opts.playback_fps));
            let frame_pts = format!("N/({pts_rate:.3}*TB)");
            let mut graph = format!("[0:v]{fit},setpts={still_pts}[prev];[{main}:v]trim=end_frame={},{fit},setpts={frame_pts}[main];", opts.frames);
            let (join, count) = if let Some(tail) = tail {
                graph.push_str(&format!("[{tail}:v]{fit},setpts={still_pts}[tail];"));
                ("[prev][main][tail]", 3)
            } else {
                ("[prev][main]", 2)
            };
            let complex = format!("{graph}{join}concat=n={count}:v=1:a=0[v]");
            args.extend(["-filter_complex", &complex, "-map", "[v]"].iter().map(|s| s.to_string()));
        } else {
            let trim = format!("trim=end_frame={},", opts.frames);
            let vf = if hold > 0.0 { format!("{trim}{fit},tpad=stop_mode=clone:stop_duration={hold_len}") } else { format!("{trim}{fit}") };
            args.extend(["-vf", &vf].iter().map(|s| s.to_string()));
        }
        args.extend(["-c:v", "libx264", "-crf", &opts.crf.to_string(), "-pix_fmt", "yuv420p"].iter().map(|s| s.to_string()));
        args.extend(extra);
        args.push(out.to_string());
        args
    };
    let full = job(playback.clone(), f64::from(opts.playback_fps), Vec::new(), &out_folder.join("full_timelapse.mp4").to_string_lossy());
    let sped = job(format!("{sped_rate:.3}"), sped_rate, vec!["-r".to_string(), playback.clone()], &out_folder.join(opts.sped_name()).to_string_lossy());
    match mode {
        "sped" => vec![(opts.sped_name(), sped)],
        "full" => vec![("full_timelapse.mp4".to_string(), full)],
        _ => vec![("full_timelapse.mp4".to_string(), full), (opts.sped_name(), sped)],
    }
}

/// The file Watch opens: a sped-only export has no full clip.
pub(super) fn primary_video(mode: &str, sped_name: &str) -> String {
    if mode == "sped" { sped_name.to_string() } else { "full_timelapse.mp4".to_string() }
}

pub(super) fn run_ffmpeg(folder: &Path, args: &[String]) -> Result<(), String> {
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(args).current_dir(folder).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            tl!("ffmpeg was not found. Install it (Windows: winget install ffmpeg, macOS: brew install ffmpeg) and restart PhotoCraft.").to_string()
        } else {
            crate::i18n::fmt(tl!("could not run ffmpeg: {error}"), &[("error", &e.to_string())])
        }
    })?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let output = err.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or(tl!("no output")).trim();
        Err(crate::i18n::fmt(tl!("ffmpeg failed: {output}"), &[("output", output)]))
    }
}

/// The target the exporter actually uses, shared by the job builder and the mini-bar readout.
pub(super) fn effective_target(state: &SessionFile, frames: u32) -> f32 {
    if state.length_mode == "natural" { frames as f32 / state.playback_fps.max(1) as f32 } else { state.target_seconds.max(0.1) }
}

/// Length of the clip the current settings will produce: the full clip plays every frame at
/// playback FPS, while a sped-only export uses the chosen target length.
pub(super) fn clip_seconds(state: &SessionFile, frames: u32) -> f64 {
    if frames == 0 {
        return 0.0;
    }
    let playback = state.playback_fps.max(1) as f64;
    let target = f64::from(effective_target(state, frames));
    // A sped export can only go as fast as one frame per playback tick; beyond that the clip is
    // naturally shorter than the requested target. Output Both opens the Full clip, so its
    // readout must use the Full duration too.
    let rate = if state.output_mode == "sped" { playback.max(f64::from(frames) / target.max(0.1)) } else { playback };
    f64::from(frames) / rate + f64::from(state.preview_seconds.max(0.0)) + f64::from(state.hold_seconds.max(0.0))
}
