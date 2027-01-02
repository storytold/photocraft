use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr};

use serde_json::Value;

use photocraft_automation::{Headless, PhotocraftMcp, security};
use photocraft_engine::{command_hints, registry};

use crate::{
    Result,
    args::{CommandsArgs, McpArgs, ServeArgs},
    output::{JsonStyle, print_json},
};

pub(crate) fn commands(a: &CommandsArgs, out: &mut dyn Write) -> Result {
    let h = Headless::new();
    let list = h.command_list();
    let all: &[Value] = list.as_array().map(Vec::as_slice).unwrap_or_default();
    if !a.ids.is_empty() {
        return describe(&h, all, &a.ids, a.json, out);
    }
    if !a.json && !a.all && a.filter.is_none() {
        return overview(all, out);
    }
    let needle = a.filter.as_deref().map(str::to_lowercase);
    let items: Vec<&Value> = all.iter().filter(|c| needle.as_ref().is_none_or(|n| registry::list_entry_matches(c, n))).collect();
    if a.json {
        return print_json(out, &Value::Array(items.into_iter().cloned().collect()), JsonStyle::Pretty);
    }
    for c in items {
        let menu = c["menu"].as_array().map(|m| m.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" > ")).unwrap_or_default();
        writeln!(out, "{:<44} {:<32} {}", field(c, "id"), field(c, "label"), menu)?;
    }
    Ok(())
}

/// The ids `commands` shows for each group: the ones scripts reach for first. A group not named
/// here shows its first few ids.
const MOST_USED: &[&[&str]] = &[
    &["actions.play", "actions.list", "actions.load"],
    &["brush.presets.list", "brush.presets.setCurrent", "brush.get"],
    &["channel.list", "channel.new", "channel.target"],
    &["document.inspect", "document.activate", "document.pixel", "document.sampleColor"],
    &["edit.fill", "edit.stroke", "edit.undo", "edit.copy", "edit.paste", "edit.transform"],
    &["file.new", "file.placeEmbedded", "file.openAs", "file.export.quickExport", "file.export.layersToFiles", "file.close"],
    &["filter.blur.gaussianBlur", "filter.sharpen.unsharpMask", "filter.noise.addNoise", "filter.convertForSmartFilters"],
    &["gradient.fill.create", "gradient.presets.list", "gradient.presets.apply"],
    &["image.imageSize", "image.canvasSize", "image.crop", "image.trim", "image.adjustments.levels", "image.adjustments.hueSaturation"],
    &[
        "layer.new.layer",
        "layer.setProps",
        "layer.select",
        "layer.translate",
        "layer.duplicate",
        "layer.layerStyle.dropShadow",
        "layer.newFillLayer.solidColor",
    ],
    &["paint.stroke", "paint.bucket", "paint.gradient"],
    &["path.list", "path.set", "path.toSelection", "path.fill"],
    &["select.rect", "select.all", "select.deselect", "select.inverse", "select.subject", "select.modify.feather"],
    &["shape.create", "shape.edit", "shape.info", "shape.rasterize"],
    &["tools.setColors", "tools.defaultColors", "tools.setBrush"],
    &["type.create", "type.edit", "type.setStyle", "type.info", "type.fonts", "type.warpText"],
    &["view.newGuide", "view.newGuideLayout", "view.clearGuides"],
];

/// Ids shown for a group [`MOST_USED`] does not name.
const SHOWN_UNRANKED: usize = 3;

fn field<'a>(c: &'a Value, key: &str) -> &'a str {
    c[key].as_str().unwrap_or("")
}

/// The part of a command id before its first dot.
fn group_of(id: &str) -> &str {
    id.split_once('.').map_or(id, |(group, _)| group)
}

/// Every group with its size and most used ids, then how to go on: short enough to read whole.
fn overview(all: &[Value], out: &mut dyn Write) -> Result {
    let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in all {
        let id = field(c, "id");
        groups.entry(group_of(id)).or_default().push(id);
    }
    for (group, ids) in &groups {
        let mut shown: Vec<&str> = MOST_USED.iter().copied().flatten().copied().filter(|id| group_of(id) == *group && ids.contains(id)).collect();
        if shown.is_empty() {
            shown = ids.iter().copied().take(SHOWN_UNRANKED).collect();
        }
        let more = if ids.len() > shown.len() { ", …" } else { "" };
        writeln!(out, "{group} ({}): {}{more}", ids.len(), shown.join(", "))?;
    }
    writeln!(
        out,
        "\n{} commands in {} groups. `photocraft-cli commands GROUP` lists one group, `commands ID...` shows parameters, `--filter TEXT` searches, `--all` lists every command, `--json` for machines.",
        all.len(),
        groups.len()
    )?;
    Ok(())
}

/// `commands ID|GROUP...`: a command's label, menu and parameters, or a group's ids with their
/// labels. Every name is looked up before anything is printed.
fn describe(h: &Headless, all: &[Value], names: &[String], json: bool, out: &mut dyn Write) -> Result {
    let mut found = Vec::new();
    for name in names {
        let group: Vec<&Value> = all.iter().filter(|c| field(c, "id").split_once('.').is_some_and(|(group, _)| group == name)).collect();
        found.push(if !group.is_empty() {
            Named::Group(group)
        } else if name.contains('.') {
            Named::Command(registry::spec(name)?)
        } else {
            return Err(crate::CliError::Other(unknown_name(all, name)));
        });
    }
    if json {
        let entry = |spec: &registry::CommandSpec| registry::list_entry(&h.session, spec, h.session.disabled_reason(spec.id));
        if let [Named::Command(spec)] = found.as_slice() {
            return print_json(out, &entry(spec), JsonStyle::Pretty);
        }
        let entries = found.iter().flat_map(|n| match n {
            Named::Command(spec) => vec![entry(spec)],
            Named::Group(group) => group.iter().map(|c| (*c).clone()).collect(),
        });
        return print_json(out, &Value::Array(entries.collect()), JsonStyle::Pretty);
    }
    for (at, named) in found.iter().enumerate() {
        if at > 0 {
            writeln!(out)?;
        }
        match named {
            Named::Command(spec) => {
                writeln!(out, "{}  {}", spec.id, spec.label)?;
                if !spec.menu.is_empty() {
                    writeln!(out, "{}", spec.menu.join(" > "))?;
                }
                if !spec.params.is_empty() {
                    writeln!(out, "\nParameters\n{}", spec.params)?;
                }
            }
            Named::Group(group) => {
                for c in group {
                    let (id, label) = (field(c, "id"), field(c, "label"));
                    // A label is left out when every word of it is already in the id.
                    let lower = id.to_lowercase();
                    if label.split(|ch: char| !ch.is_alphanumeric()).all(|word| lower.contains(&word.to_lowercase())) {
                        writeln!(out, "{id}")?;
                    } else {
                        writeln!(out, "{id}  {label}")?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// The error for a `name` without a dot that is no group: the groups and commands spelled like it, then where to look.
fn unknown_name(all: &[Value], name: &str) -> String {
    let groups: BTreeSet<&str> = all.iter().map(|c| group_of(field(c, "id"))).collect();
    let near = command_hints::near_matches(name, groups.into_iter().chain(all.iter().map(|c| field(c, "id"))));
    let hint = if near.is_empty() { ";".into() } else { command_hints::did_you_mean(&near) };
    format!("unknown command or group `{name}`{hint} `photocraft-cli commands` lists the groups")
}

/// What one `commands` argument names.
enum Named<'a> {
    Command(&'static registry::CommandSpec),
    Group(Vec<&'a Value>),
}

pub(crate) fn serve(a: &ServeArgs, err: &mut dyn Write) -> Result {
    use std::sync::{Arc, Mutex};
    let mut h = Headless::with_workspace(a.automation.workspace()?);
    let policy = crate::gpu::GpuPolicy::from_args(&a.gpu)?;
    policy.apply_to_headless(&mut h);
    for d in h.drain_diagnostics() {
        let _ = writeln!(err, "warning: {d}");
    }
    let h = Arc::new(Mutex::new(h));
    match a.port {
        Some(port) => {
            if a.port_from_env {
                // Name the mode switch: an exported variable changes what this command does, and
                // unsetting it (or setting it empty) is the way back to stdio.
                let _ = writeln!(err, "photocraft-cli: PHOTOCRAFT_CONTROL_PORT={port} is set; serving on TCP instead of stdio (unset it to serve stdio)");
            }
            let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port)).to_string();
            let (supplied, token_file) = (a.control.control_token.as_deref(), a.control.control_token_file.as_deref());
            let token = security::server_token(supplied, token_file)?;
            if let Some(path) = token_file {
                let _ = writeln!(err, "photocraft-cli control token file: {}", path.display());
            } else if supplied.is_none() {
                let _ = writeln!(err, "photocraft-cli control token: {token}");
            }
            photocraft_automation::rpc::serve_tcp(&addr, h, token, |local| {
                let _ = writeln!(err, "photocraft-cli serving on {local}");
            })?;
            Ok(())
        }
        None => {
            let stdin = std::io::stdin();
            Ok(photocraft_automation::rpc::serve_lines(&h, stdin.lock(), std::io::stdout())?)
        }
    }
}

/// `mcp`: with the suite's `AI-MCP` flag, the open window when agents may use it, otherwise
/// headless (`mcp_live`); without the flag headless, as before it; `--headless` always headless;
/// `--bridge` (or PHOTOCRAFT_CONTROL_PORT) a `photocraft --control` app.
pub(crate) fn mcp(a: &McpArgs, err: &mut dyn Write) -> Result {
    let server = match &a.bridge {
        // `--no-system-fonts` never gets here with the window: `parse` refuses it (the window has its own fonts).
        None if !a.headless && craft::automation::agents::mcp_flag() => PhotocraftMcp::live(live_config(a)?),
        Some(addr) => {
            if a.bridge_from_env {
                // Name the mode switch, as `serve` does: the way back to headless is to unset it.
                let _ = writeln!(
                    err,
                    "photocraft-cli: PHOTOCRAFT_CONTROL_PORT is set; bridging to the app on {addr} instead of a headless engine (unset it to run headless)"
                );
            }
            let token = security::client_token(a.control.control_token.as_deref(), a.control.control_token_file.as_deref())?;
            PhotocraftMcp::bridge(&addr.to_string(), &token)?
        }
        None => {
            let mut h = Headless::with_workspace(a.automation.workspace()?);
            let policy = crate::gpu::GpuPolicy::from_args(&a.gpu)?;
            policy.apply_to_headless(&mut h);
            for d in h.drain_diagnostics() {
                let _ = writeln!(err, "warning: {d}");
            }
            PhotocraftMcp::with_headless(h)
        }
    };
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let result = rt.block_on(server.serve_stdio());
    // Tokio's stdio reader runs on a blocking thread. On Windows a pending read on
    // stdin can outlive the cancelled async task even after the idle deadline fires.
    // Dropping the runtime normally waits forever for that read to finish, preventing
    // main from reaching process exit when the client leaves its pipe open (#3660).
    // Give cooperative tasks (including short in-flight blocking work) 1s to finish,
    // without waiting indefinitely on stdin or long-running calls after EOF/idle.
    rt.shutdown_timeout(std::time::Duration::from_secs(1));
    Ok(result?)
}

/// `mcp`: the app's settings folder, the closed-app override, the app launcher, and the headless
/// session's roots and rendering for when it works without the window.
fn live_config(a: &McpArgs) -> Result<photocraft_automation::live::LiveConfig> {
    let other = |m: &str| crate::CliError::Other(m.to_string());
    let dir = photocraft_automation::app_dirs::from_env()
        .dir
        .ok_or_else(|| other("can't find PhotoCraft's settings folder (no home folder; set PHOTOCRAFT_CONFIG_DIR)"))?;
    let mut config = photocraft_automation::live::LiveConfig::new(dir);
    config.when_closed = a.when_closed;
    // As a headless `mcp` always did: folders that can't be opened stop the start, before the
    // server answers anything, rather than at the first call that would fall back to them.
    a.automation.workspace()?;
    config.read_roots.clone_from(&a.automation.automation_read_root);
    config.write_root = a.automation.automation_write_root.clone();
    config.launch = std::env::current_exe().ok().and_then(|exe| photocraft_automation::live::launcher(&exe));
    let policy = crate::gpu::GpuPolicy::from_args(&a.gpu)?;
    config.prepare_headless = Some(Box::new(move |h| {
        policy.apply_to_headless(h);
        // stdout carries the protocol; the warnings a headless start has go to stderr.
        let mut err = std::io::stderr();
        for d in h.drain_diagnostics() {
            let _ = writeln!(err, "warning: {d}");
        }
    }));
    Ok(config)
}

#[cfg(test)]
mod most_used_tests {
    /// A renamed command must not drop out of the overview unnoticed.
    #[test]
    fn every_most_used_id_is_a_command() {
        let list = super::Headless::new().command_list();
        for id in super::MOST_USED.iter().copied().flatten() {
            assert!(list.as_array().is_some_and(|l| l.iter().any(|c| c["id"] == *id)), "{id}");
        }
    }
}
