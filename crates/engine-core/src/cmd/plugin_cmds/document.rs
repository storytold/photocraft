//! Whole-document plug-ins use the host's existing image and job operations.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, mpsc},
    time::Duration,
};

use photocraft_algo::resample::{Resample, resize_surface_in_canvas};
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use photocraft_geom::{Affine, Rect, Size};
use photocraft_plugins::{
    Plugin,
    manifest::{ExternalToolSpec, ResizeSpec, ToolProgress, document_scale, expand_document_template},
};
use photocraft_raster::Interrupt;
use process_wrap::std::CommandWrap;
use serde_json::{Map, Value, json};

use super::{RUN_DOCUMENT, bad, err};
use crate::{
    EngineError, Result, Session, image_cmds,
    jobs::{self, JobCtx},
};

pub(super) fn run(session: &mut Session, plugin: Arc<Plugin>, params: &Value) -> Result<Value> {
    let manifest = plugin.manifest();
    let spec = manifest.document.as_ref().ok_or_else(|| bad(RUN_DOCUMENT, "expected a document plug-in"))?;
    if spec.external_tool.is_some() && session.authorize.is_some() {
        return Err(bad(RUN_DOCUMENT, "external tools are unavailable in restricted automation sessions"));
    }
    let values = manifest.resolve_params(params).map_err(err)?;
    let scale = spec
        .scale_parameter
        .as_ref()
        .map(|name| values.get(name).and_then(Value::as_str).and_then(document_scale).ok_or_else(|| bad(RUN_DOCUMENT, "invalid scale")))
        .transpose()?;
    if let (Some(scale), Some(tool)) = (scale, &spec.external_tool) {
        for (name, value) in &values {
            if let Some(scales) = scalar(value).and_then(|label| tool.bindings.get(name)?.get(&label)?.get("scales")).and_then(Value::as_array)
                && !scales.iter().any(|allowed| allowed.as_f64() == Some(scale))
            {
                return Err(bad(RUN_DOCUMENT, format!("{name} {value} is unavailable at {scale}x")));
            }
        }
    }
    let layer_name = spec.layer_name.as_ref().map(|name| expand(name, &values)).transpose()?.unwrap_or_else(|| manifest.name.clone());
    if layer_name.trim().is_empty() || layer_name.chars().any(char::is_control) {
        return Err(bad(RUN_DOCUMENT, "invalid result layer name"));
    }
    let doc = session.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let old = doc.size;
    let target = spec
        .resize
        .or_else(|| scale.map(|scale| ResizeSpec { width: scale, height: scale }))
        .map(|scale| {
            let w = (f64::from(old.width) * scale.width).round().max(1.0);
            let h = (f64::from(old.height) * scale.height).round().max(1.0);
            if w > 300_000.0 || h > 300_000.0 {
                return Err(bad(RUN_DOCUMENT, "the requested size exceeds the document limit"));
            }
            Ok(Size::new(w as u32, h as u32))
        })
        .transpose()?;
    if let Some(size) = target.filter(|size| *size != old) {
        image_cmds::check_resample_budget(RUN_DOCUMENT, &doc, size.width, size.height, "")?;
        crate::memory_gate::ensure("resize the image", crate::memory_gate::image_size_need(&doc, size.width, size.height))?;
    }
    let label = manifest.name.clone();
    let history_label = label.clone();
    jobs::run(
        session,
        &label,
        true,
        move |ctx| {
            let mut doc = (*doc).clone();
            let manifest = plugin.manifest();
            let spec = manifest.document.as_ref().ok_or_else(|| bad(RUN_DOCUMENT, "expected a document plug-in"))?;
            let result = spec.external_tool.as_ref().map(|tool| run_tool(&doc, &plugin, tool, &values, ctx)).transpose()?;
            ctx.check()?;
            if let Some(size) = target.filter(|size| *size != old) {
                ctx.progress(0.93, "Resizing document");
                doc.selection = None;
                let filter = if doc.mode == photocraft_color::ColorMode::Indexed { Resample::Nearest } else { Resample::Bicubic };
                crate::canvas_geom::keeping_count_points(&mut doc, |doc| image_cmds::resample_doc(doc, RUN_DOCUMENT, size.width, size.height, filter))?;
            }
            let layer = result.map(|result| insert_result(&mut doc, result, &layer_name, target)).transpose()?;
            ctx.check()?;
            ctx.progress(1.0, "Finished");
            Ok((doc, layer, manifest.id.clone()))
        },
        move |session, (prepared, layer, id)| {
            let size = prepared.size;
            let map = (size != old)
                .then(|| Affine { m: [f64::from(size.width) / f64::from(old.width), 0.0, 0.0, f64::from(size.height) / f64::from(old.height), 0.0, 0.0] });
            if size != old || layer.is_some() {
                session.edit_with_sampler_map(&history_label, map, move |doc, active| {
                    *doc = prepared;
                    if layer.is_some() {
                        *active = layer;
                    }
                    Ok(())
                })?;
            }
            Ok(json!({"plugin": id, "layer": layer.map(|id| id.0), "width": size.width, "height": size.height}))
        },
    )
}

fn insert_result(doc: &mut Document, mut image: Document, label: &str, target: Option<Size>) -> Result<LayerId> {
    if let Some(size) = target.filter(|size| *size != image.size) {
        image_cmds::check_resample_budget(RUN_DOCUMENT, &image, size.width, size.height, "")?;
        let source = image.size;
        let surface = image.layers.first_mut().and_then(Layer::surface_mut).ok_or_else(|| other("The tool output has no pixels"))?;
        *surface = resize_surface_in_canvas(
            surface,
            f64::from(size.width) / f64::from(source.width),
            f64::from(size.height) / f64::from(source.height),
            Resample::Bicubic,
            Rect::from_size(source),
        );
    }
    let pixels = image.layers.first().and_then(Layer::surface).ok_or_else(|| other("The tool output has no pixels"))?;
    let format = doc.pixel_format();
    let profile = crate::color_cmds::document_profile(doc);
    let source = crate::color_cmds::document_profile(&image);
    let pixels = if source.to_bytes() == profile.to_bytes()
        || !matches!(
            doc.mode,
            photocraft_color::ColorMode::Rgb | photocraft_color::ColorMode::Grayscale | photocraft_color::ColorMode::Cmyk | photocraft_color::ColorMode::Lab
        ) {
        pixels.convert(format)
    } else {
        let transform = craft_cms::Transform::new(&source, &profile, craft_cms::Intent::RelativeColorimetric, true).map_err(other)?;
        crate::color_cmds::convert_surface(pixels, image.pixel_format().mode, format, &transform)
    };
    let mut layer = Layer::raster(label, format);
    layer.content = LayerContent::Raster(pixels);
    Ok(doc.insert_above(None, layer))
}

fn other(error: impl std::fmt::Display) -> EngineError {
    EngineError::Other(error.to_string())
}

fn tool_io_error(error: photocraft_io::IoError) -> EngineError {
    match error {
        photocraft_io::IoError::Cancelled => EngineError::Cancelled,
        error => other(error),
    }
}

fn plugin_dir(plugin: &Plugin) -> Result<Option<PathBuf>> {
    plugin.source().map(|source| std::path::absolute(source).map(|path| path.parent().unwrap_or(&path).to_owned()).map_err(other)).transpose()
}

fn program(root: Option<&Path>, work_dir: &Path, name: &str) -> Result<(PathBuf, PathBuf)> {
    let path = Path::new(name);
    let local = path.is_absolute().then(|| path.to_owned()).or_else(|| root.map(|dir| dir.join(path)));
    let bare_name = path.file_name() == Some(path.as_os_str());
    let (program, cwd) = if let Some(local) = local.filter(|path| !bare_name || path.is_file()) {
        let cwd = local.parent().unwrap_or(work_dir).to_owned();
        (local, cwd)
    } else {
        if !bare_name {
            return Err(other(format!("Relative external tool {name:?} requires a plug-in loaded from a file")));
        }
        let paths = std::env::var_os("PATH").unwrap_or_default();
        let program = std::env::split_paths(&paths)
            .filter(|dir| dir.is_absolute())
            .map(|dir| {
                let file = dir.join(path);
                if cfg!(windows) && file.extension().is_none() { file.with_extension("exe") } else { file }
            })
            .find(|file| file.is_file())
            .ok_or_else(|| other(format!("External tool {name:?} was not found")))?;
        (program, root.unwrap_or(work_dir).to_owned())
    };
    if !program.is_file() || (cfg!(windows) && !program.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))) {
        return Err(other(format!("External tool is missing or is not an executable: {}", program.display())));
    }
    Ok((program, cwd))
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        _ => None,
    }
}

fn tool_path(path: &Path) -> Result<Value> {
    path.to_str().map(|path| Value::String(path.to_owned())).ok_or_else(|| other("Tool argument paths must be valid Unicode"))
}

fn expand(template: &str, vars: &Map<String, Value>) -> Result<String> {
    expand_document_template(template, |key, _| {
        match key.split_once('.') {
            Some((name, field)) => vars.get(name).and_then(|value| value.get(field)),
            None => vars.get(key).map(|value| value.get("value").unwrap_or(value)),
        }
        .and_then(scalar)
    })
    .map_err(|error| {
        if !vars.contains_key("filter_dir") && error == "Invalid template placeholder {filter_dir}" {
            other("{filter_dir} requires a plug-in loaded from a file")
        } else {
            other(error)
        }
    })
}

fn tool_args(tool: &ExternalToolSpec, vars: &Map<String, Value>) -> Result<Vec<String>> {
    let mut args = Vec::new();
    for arg in &tool.args {
        let list = arg.strip_prefix('{').and_then(|s| s.strip_suffix('}')).and_then(|name| vars.get(name)).and_then(Value::as_array);
        if let Some(list) = list {
            for arg in list {
                args.push(scalar(arg).ok_or_else(|| other("Invalid tool argument list"))?);
            }
        } else {
            args.push(expand(arg, vars)?);
        }
    }
    Ok(args)
}

fn run_tool(doc: &Document, plugin: &Plugin, tool: &ExternalToolSpec, params: &Map<String, Value>, ctx: &JobCtx) -> Result<Document> {
    let root = plugin_dir(plugin)?;
    let tmp = tempfile::tempdir().map_err(other)?;
    let (program, cwd) = program(root.as_deref(), tmp.path(), &tool.program)?;
    let input = tmp.path().join("input.png");
    let output = tmp.path().join("output.png");
    let mut vars: Map<String, Value> = params
        .iter()
        .map(|(name, value)| {
            let mapped = scalar(value).and_then(|label| tool.bindings.get(name)?.get(&label)).unwrap_or(value);
            (name.clone(), mapped.clone())
        })
        .collect();
    vars.extend([
        ("input".into(), tool_path(&input)?),
        ("output".into(), tool_path(&output)?),
        ("command_dir".into(), tool_path(program.parent().unwrap_or(&cwd))?),
    ]);
    if let Some(root) = &root {
        vars.insert("filter_dir".into(), tool_path(root)?);
    }
    for file in &tool.requires {
        let file = cwd.join(expand(file, &vars)?);
        if !file.is_file() {
            return Err(other(format!("Required file missing: {}", file.display())));
        }
    }
    let args = tool_args(tool, &vars)?;
    ctx.progress(0.01, "Exporting a flattened PNG");
    let cancelled = || ctx.cancelled();
    let ctl = Interrupt::cancel_only(&cancelled);
    let png = photocraft_io::export_color_managed_preview_png(doc, &ctl, None).map_err(tool_io_error)?;
    std::fs::write(&input, png.bytes).map_err(other)?;
    ctx.check()?;
    ctx.progress(0.08, "Running external tool");
    execute(&program, &cwd, &args, tool.progress, ctx)?;
    ctx.check()?;
    ctx.progress(0.89, "Reading the result");
    let metadata = std::fs::symlink_metadata(&output).map_err(|error| other(format!("Cannot open tool output: {error}")))?;
    if !metadata.is_file() {
        return Err(other("External tool output must be a regular PNG file"));
    }
    crate::memory_gate::ensure("read the tool output", metadata.len().saturating_mul(2))?;
    let mut file = std::fs::File::open(&output).map_err(other)?;
    let mut signature = [0; 8];
    file.read_exact(&mut signature).map_err(other)?;
    if signature != *b"\x89PNG\r\n\x1a\n" || !file.metadata().map_err(other)?.is_file() {
        return Err(other("External tool output must be a PNG file"));
    }
    let mut bytes = signature.to_vec();
    file.take(metadata.len().saturating_sub(8)).read_to_end(&mut bytes).map_err(other)?;
    crate::memory_gate::ensure("load the tool output", crate::memory_gate::place_need(&bytes, doc.pixel_format().bytes_per_pixel()))?;
    let imported = photocraft_io::import_with("output.png", &bytes, &ctl).map_err(tool_io_error)?;
    Ok(imported.document)
}

fn progress_fraction(mode: ToolProgress, line: &str) -> Option<f32> {
    let line = line.trim();
    match mode {
        ToolProgress::None => None,
        ToolProgress::Percent => line.strip_suffix('%')?.split_whitespace().last()?.parse::<f32>().ok().map(|n| n / 100.0),
        ToolProgress::SdCli => {
            let (_, tail) = line.rsplit_once('|')?;
            let (done, total) = tail.split_whitespace().next()?.split_once('/')?;
            let total = total.parse::<f32>().ok()?;
            (total > 0.0).then_some(done.parse::<f32>().ok()? / total)
        }
    }
    .filter(|n| n.is_finite() && (0.0..=1.0).contains(n))
}

#[cfg(test)]
#[test]
fn tool_progress_reads_ai_process_output() {
    for (mode, output) in [(ToolProgress::Percent, "50.00%\r"), (ToolProgress::SdCli, "|====    | 5/10 - 6.12it/s")] {
        assert_eq!(progress_fraction(mode, output), Some(0.5));
        assert_eq!(progress_fraction(mode, "failed to load model"), None);
    }
    assert_eq!(progress_fraction(ToolProgress::Percent, "150%"), None);
    assert_eq!(progress_fraction(ToolProgress::SdCli, "|        | 0/0"), None);
}

/// Reads an entire pipe while retaining at most one diagnostic line and one partial line.
fn drain_output(mut pipe: impl Read, progress: ToolProgress, ctx: &JobCtx) -> String {
    const MAX_LINE: usize = 1024;
    let mut chunk = [0; 8192];
    let mut line = Vec::with_capacity(MAX_LINE);
    let mut last = String::new();
    let mut finish_line = |line: &[u8]| {
        let text = String::from_utf8_lossy(line);
        if let Some(fraction) = progress_fraction(progress, &text) {
            ctx.progress(0.08 + 0.80 * fraction, "");
        } else if !text.trim().is_empty() {
            text.trim().clone_into(&mut last);
        }
    };
    loop {
        let count = match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        for &byte in &chunk[..count] {
            if matches!(byte, b'\r' | b'\n') {
                finish_line(&line);
                line.clear();
            } else if line.len() < MAX_LINE {
                line.push(byte);
            }
        }
    }
    finish_line(&line);
    last
}

fn read_output(pipe: impl Read + Send + 'static, progress: ToolProgress, ctx: &JobCtx) -> Result<mpsc::Receiver<String>> {
    let (report, output) = mpsc::sync_channel(1);
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name("photocraft-tool-output".into())
        .spawn(move || {
            let _ = report.send(drain_output(pipe, progress, &ctx));
        })
        .map_err(other)?;
    Ok(output)
}

#[cfg(test)]
#[test]
fn tool_output_drains_long_lines_and_keeps_last_diagnostic() {
    let mut output = vec![b'x'; 128 * 1024];
    output.extend_from_slice(b"\r\nignored diagnostic\r\nlast error\r\n25.00%");
    assert_eq!(drain_output(output.as_slice(), ToolProgress::Percent, &JobCtx::default()), "last error");
    assert_eq!(drain_output(&output[..128 * 1024], ToolProgress::None, &JobCtx::default()).len(), 1024);
}

#[cfg(all(test, unix))]
#[test]
fn successful_tool_waits_for_inherited_output_streams() {
    let temp = tempfile::tempdir().unwrap();
    let run = |script: &str| execute(Path::new("/bin/sh"), temp.path(), &["-c".into(), script.into()], ToolProgress::None, &JobCtx::default());
    run("(sleep 0.1; printf done > output.png) & exit 0").unwrap();
    assert_eq!(std::fs::read(temp.path().join("output.png")).unwrap(), b"done");
    let error = run("sleep 30 & exit 0").unwrap_err();
    assert!(error.to_string().contains("did not close their output streams"));
}

#[cfg(test)]
#[test]
fn in_memory_plugin_requires_a_source_for_relative_tool_paths() {
    let temp = tempfile::tempdir().unwrap();
    let error = program(None, temp.path(), "tools/tool.exe").unwrap_err();
    assert!(error.to_string().contains("requires a plug-in loaded from a file"));
}

fn execute(program: &Path, cwd: &Path, args: &[String], progress: ToolProgress, ctx: &JobCtx) -> Result<()> {
    let mut command = CommandWrap::with_new(program, |command| {
        command.args(args).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    });
    #[cfg(windows)]
    command.wrap(process_wrap::std::CreationFlags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)).wrap(process_wrap::std::JobObject);
    #[cfg(unix)]
    command.wrap(process_wrap::std::ProcessGroup::leader());

    let mut child = command.spawn().map_err(|error| other(format!("{}: {error}", program.display())))?;
    let result = (|| {
        let stdout = read_output(child.stdout().take().ok_or_else(|| other("Missing tool stdout"))?, progress, ctx)?;
        let stderr = read_output(child.stderr().take().ok_or_else(|| other("Missing tool stderr"))?, progress, ctx)?;
        loop {
            ctx.check()?;
            if let Some(status) = child.inner_mut().try_wait().map_err(other)? {
                ctx.check()?;
                if status.success() {
                    let deadline = std::time::Instant::now() + Duration::from_secs(2);
                    for reader in [&stdout, &stderr] {
                        loop {
                            ctx.check()?;
                            match reader.recv_timeout(Duration::from_millis(20)) {
                                Ok(_) => break,
                                Err(mpsc::RecvTimeoutError::Timeout) if std::time::Instant::now() < deadline => {}
                                Err(mpsc::RecvTimeoutError::Timeout) => return Err(other("External tool workers did not close their output streams")),
                                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(other("External tool output reader stopped unexpectedly")),
                            }
                        }
                    }
                    return Ok(());
                }
                // Bound the wait even if a tool allowed a descendant to keep a pipe open.
                let timeout = Duration::from_millis(150);
                let mut last = stderr.recv_timeout(timeout).unwrap_or_default();
                if last.is_empty() {
                    last = stdout.recv_timeout(timeout).unwrap_or_default();
                }
                return Err(other(format!("External tool exited with {status}: {last}")));
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    })();
    // The detached readers drain independently. Signal the entire group even on success
    // so descendants cannot keep the pipes open. Wait only for the direct child.
    let _ = child.start_kill();
    let _ = child.inner_mut().wait();
    result
}
