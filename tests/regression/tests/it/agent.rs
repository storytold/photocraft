use std::fs::{self, File};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use craft_testkit::image::{PngLimits, decode_png};
use craft_testkit::mcp::{McpChild, McpLimits};
use serde_json::{Value, json};

use crate::TestResult;
use crate::document::Marker;
use crate::harness::{Case, ChildProcess, Report, ensure, run};

const DOCUMENT_URI: &str = "photocraft://document";

#[test]
fn bundled_agent_document_flow() -> TestResult<()> {
    run(exercise)
}

fn exercise(case: &Case, report: &mut Report) -> TestResult<()> {
    let cli = case.executable("photocraft-cli")?;
    let marker = Marker::load(case)?;
    let documents = case.prepare_documents("")?;
    let source = "agent-marker.png";
    marker.write(&documents.join(source))?;
    let original = fs::read(documents.join(source))?;
    let release = report.check("bundled-cli-identifies-the-packaged-build", || cli_version(case, &cli))?;
    let args: [&std::ffi::OsStr; 7] = [
        "mcp".as_ref(),
        "--headless".as_ref(),
        "--no-gpu".as_ref(),
        "--automation-read-root".as_ref(),
        documents.as_os_str(),
        "--automation-write-root".as_ref(),
        documents.as_os_str(),
    ];
    let limits = McpLimits {
        max_line_bytes: 2 * 1024 * 1024,
        request_timeout: Duration::from_secs(12),
        initialize_timeout: Duration::from_secs(12),
        close_grace: Duration::from_secs(5),
        stderr_tail_bytes: 64 * 1024,
        ..McpLimits::default()
    };
    let mut mcp = McpChild::spawn_with_limits(&cli, args, case.app_env(), limits)?;
    let document = Document { directory: &documents, name: source, original: &original, size: marker.size() };
    let result = check_document_flow(case, report, &mut mcp, &document, &release);
    let stderr = mcp.stderr_tail();
    let closed = mcp.close();
    let log = closed.as_ref().map_or(stderr.as_slice(), |outcome| outcome.stderr.as_slice());
    fs::write(case.evidence().join("mcp.log"), log)?;
    result?;
    let closed = closed?;
    ensure(!closed.forced && closed.status.is_some_and(|status| status.success()), "MCP server failed to exit after EOF")
}

fn cli_version(case: &Case, cli: &Path) -> TestResult<String> {
    let path = case.work().join("version.stdout");
    let mut process = ChildProcess(
        Command::new(cli)
            .arg("--version")
            .envs(case.app_env())
            .stdin(Stdio::null())
            .stdout(File::create(&path)?)
            .stderr(File::create(case.evidence().join("cli-version.stderr"))?)
            .spawn()?,
    );
    ensure(process.wait(Duration::from_secs(10))?.success(), "PhotoCraft CLI --version failed")?;
    let text = fs::read_to_string(path)?;
    let release = text.trim();
    case.save_json("cli-version.json", &json!({"version": release}))?;
    ensure(release.starts_with("photocraft-cli "), "CLI version missing")?;
    Ok(release.split_whitespace().nth(1).ok_or("CLI version missing")?.to_owned())
}

struct Document<'a> {
    directory: &'a Path,
    name: &'a str,
    original: &'a [u8],
    size: [i32; 2],
}

fn check_document_flow(case: &Case, report: &mut Report, mcp: &mut McpChild, document: &Document<'_>, version: &str) -> TestResult<()> {
    report.check("mcp-discovers-the-document-resource-and-tools", || {
        let initialized = mcp.initialize("2024-11-05")?;
        ensure(initialized["serverInfo"]["version"] == version, "MCP and the bundled CLI report different versions")?;
        let resources = mcp.request("resources/list", json!({}))?;
        let tools = mcp.list_tools()?;
        ensure(resources["resources"].as_array().is_some_and(|rows| rows.iter().any(|row| row["uri"] == DOCUMENT_URI)), "active document resource is missing")?;
        ensure(["doc_open", "doc_export", "render_preview"].iter().all(|name| tools.iter().any(|tool| tool["name"] == *name)), "document tools are missing")
    })?;

    report.check("mcp-open-updates-the-live-document-resource", || {
        let opened = tool_json(mcp, "doc_open", json!({"path": document.name}))?;
        ensure(is_document(&opened, document), "MCP opened the wrong document")?;
        let resource = mcp.request("resources/read", json!({"uri": DOCUMENT_URI}))?;
        let state = parse_text(&resource["contents"][0])?;
        case.save_json("mcp-document.json", &state)?;
        ensure(is_document(state.get("document").unwrap_or(&state), document), "document resource did not update after opening the fixture")
    })?;

    report.check("mcp-preview-honors-requested-size", || {
        let preview = tool_content(mcp, "render_preview", json!({"max_side": 48}))?;
        let png = STANDARD.decode(preview["data"].as_str().ok_or("MCP preview has no image data")?)?;
        ensure(preview["mimeType"] == "image/png", "MCP did not return a PNG preview")?;
        let decoded = decode_png(&png, PngLimits::default())?;
        let (width, height) = (decoded.width(), decoded.height());
        ensure(width.max(height) == 48 && width.min(height) > 0, format!("preview dimensions were {width}×{height}"))?;
        fs::write(case.evidence().join("mcp-preview.png"), png)?;
        Ok(())
    })?;

    report.check("mcp-quality-settings-change-export-bytes", || {
        for (path, quality) in [("low.jpg", 15), ("high.jpg", 95)] {
            tool_content(mcp, "doc_export", json!({"path": path, "quality": quality}))?;
        }
        let low = fs::read(document.directory.join("low.jpg"))?;
        let high = fs::read(document.directory.join("high.jpg"))?;
        ensure(low.starts_with(&[0xff, 0xd8]) && high.starts_with(&[0xff, 0xd8]) && low != high, "low and high quality did not produce distinct JPEGs")?;
        ensure(fs::read(document.directory.join(document.name))? == document.original, "JPEG exports changed the source PNG")?;
        case.save_json("jpeg-exports.json", &json!({"low_bytes": low.len(), "high_bytes": high.len()}))
    })?;

    report.check("mcp-rejects-invalid-parameters-without-losing-the-document", || {
        let failed = mcp.call_tool("doc_open", json!({"path": 17}))?;
        ensure(
            failed["isError"] == true && failed["content"][0]["text"].as_str().is_some_and(|text| text.to_lowercase().contains("string")),
            "invalid path type did not return a useful input error",
        )?;
        let inspected = tool_json(mcp, "doc_inspect", json!({}))?;
        ensure(inspected.get("document").unwrap_or(&inspected)["name"] == document.name, "invalid request displaced the open document")
    })
}

fn is_document(value: &Value, document: &Document<'_>) -> bool {
    value["name"] == document.name && value["width"] == document.size[0] && value["height"] == document.size[1]
}

fn parse_text(content: &Value) -> TestResult<Value> {
    let text = content["text"].as_str().ok_or("MCP reply has no text content")?;
    Ok(serde_json::from_str(text)?)
}

fn tool_json(mcp: &mut McpChild, name: &str, args: Value) -> TestResult<Value> {
    parse_text(&tool_content(mcp, name, args)?)
}

fn tool_content(mcp: &mut McpChild, name: &str, args: Value) -> TestResult<Value> {
    let reply = mcp.call_tool(name, args)?;
    ensure(reply["isError"] != true, format!("MCP tool {name}: {reply}"))?;
    reply["content"].get(0).cloned().ok_or_else(|| format!("MCP tool {name} has no content").into())
}
