//! Content Credentials on a document (#16838) through the headless server: `doc.save` and the MCP `doc_save` tool are
//! document saves, so a document with the credentials on says they could not be attached, as the desktop Save does. A
//! `.pcraft` save keeps the flag and says nothing, and `doc_export` is an export, which says nothing either.

use crate::renderer_save::DiagnosingRenderer;
use photocraft_automation::workspace::AuthorizedWorkspace;
use photocraft_automation::{Headless, PhotocraftMcp};
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use photocraft_engine::color_cmds::ColorExt;
use rmcp::model::{CallToolRequestParams, ClientConfig};
use rmcp::{ClientHandler, ServiceExt};
use serde_json::{Value, json};

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!(
        "pc-credentials-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Best-effort: a leftover temp folder must not fail a test whose assertions passed.
fn cleanup(dir: &std::path::Path) {
    let _ = std::fs::remove_dir_all(dir);
}

fn says_not_attached(r: &Value) -> bool {
    r["warnings"].as_array().unwrap().iter().any(|w| w == photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED)
}

#[test]
fn headless_doc_save_says_the_credentials_could_not_be_attached() {
    let dir = tmp("rpc");
    let mut h = Headless::trusted_local();
    h.handle("engine.execute", json!({"command": "prefs.set", "params": {"path": "historyLog.contentCredentials.document", "value": "all"}})).unwrap();
    h.handle("doc.new", json!({"width": 4, "height": 4})).unwrap();
    assert!(h.session.active().unwrap().doc.content_credentials);

    let png = h.handle("doc.save", json!({"path": dir.join("a.png").to_str().unwrap()})).unwrap();
    assert!(says_not_attached(&png), "{png}");
    let psd = h.handle("doc.save", json!({"path": dir.join("a.psd").to_str().unwrap()})).unwrap();
    assert!(says_not_attached(&psd), "{psd}");
    let native = h.handle("doc.save", json!({"path": dir.join("a.pcraft").to_str().unwrap()})).unwrap();
    assert!(!says_not_attached(&native), "{native}");
    cleanup(&dir);
}

#[derive(Clone, Default)]
struct Client;
impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

#[tokio::test]
async fn mcp_doc_save_warns_and_doc_export_does_not() {
    let dir = tmp("mcp");
    let (s, c) = tokio::io::duplex(1 << 20);
    // The preference is set on the session: the MCP tools have no `prefs.set`.
    let mut h = Headless::trusted_local();
    h.session.execute("prefs.set", json!({"path": "historyLog.contentCredentials.document", "value": "all"})).unwrap();
    let server = tokio::spawn(async move {
        if let Ok(running) = PhotocraftMcp::with_headless(h).serve(s).await {
            let _ = running.waiting().await;
        }
    });
    let c = Client.serve(c).await.expect("client init");
    let tool = async |name: &str, args: Value| -> Value {
        let mut p = CallToolRequestParams::new(name.to_owned());
        if let Value::Object(m) = args {
            p = p.with_arguments(m);
        }
        let r = c.call_tool(p).await.expect("call_tool transport");
        let text = r.content.iter().filter_map(|c| c.as_text()).map(|t| t.text.clone()).collect::<Vec<_>>().join("\n");
        assert_ne!(r.is_error, Some(true), "{name} failed: {text}");
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    };
    tool("doc_new", json!({"width": 4, "height": 4})).await;

    let saved = tool("doc_save", json!({"path": dir.join("saved.png").to_str().unwrap()})).await;
    assert!(says_not_attached(&saved), "{saved}");
    let exported = tool("doc_export", json!({"path": dir.join("exported.png").to_str().unwrap()})).await;
    assert!(!says_not_attached(&exported), "{exported}");

    c.cancel().await.unwrap();
    server.await.unwrap();
    cleanup(&dir);
}

/// A document with Content Credentials on, as the Document Settings preference makes a new one.
fn credentialed() -> Document {
    let mut doc = Document::with_background("credentials", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.content_credentials = true;
    // Two layers, so the export composites through the renderer and it has diagnostics to report.
    let mut top = doc.layers[0].clone();
    top.name = "top".into();
    doc.layers.push(top);
    doc
}

fn says_saved_without_them(diagnostics: &[String]) -> bool {
    diagnostics.iter().any(|d| d == photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED)
}

/// The save warning says the file was saved; a save whose write fails keeps the renderer's diagnostics for the next
/// drain (the next `doc.render`, MCP `doc_save`'s stderr) but not that warning.
#[test]
fn a_failed_workspace_write_does_not_say_the_file_was_saved_without_credentials() {
    let dir = tmp("workspace-blocked");
    let root = dir.join("root");
    std::fs::create_dir_all(&root).unwrap();
    // An ordinary file where the target's folder should be: encoding succeeds, the write fails.
    std::fs::write(root.join("blocked"), b"a file, not a folder").unwrap();
    let workspace = AuthorizedWorkspace::new(Some(&root), Some(&root)).expect("authorized workspace");
    let mut h = Headless::with_workspace(workspace);
    h.session.open_document(credentialed(), None);
    h.set_renderer(Some(Box::new(DiagnosingRenderer { diagnostics: Vec::new() })));

    let opts = photocraft_io::ExportOptions { document_save: true, ..Default::default() };
    let res = h.save(None, Some(&root.join("blocked").join("a.png")), Some("png"), &opts);
    assert!(res.is_err(), "a write under a file must fail: {res:?}");
    let diagnostics = h.drain_diagnostics();
    assert!(!says_saved_without_them(&diagnostics), "{diagnostics:?}");
    assert!(diagnostics.iter().any(|d| d.contains("failed write")), "renderer diagnostics are kept: {diagnostics:?}");
    // The workspace holds the root open; Windows can't remove an open folder.
    drop(h);
    cleanup(&dir);
}

#[test]
fn a_failed_local_write_does_not_say_the_file_was_saved_without_credentials() {
    let dir = tmp("local-blocked");
    // A folder at the destination makes the final atomic rename fail after encoding.
    let target = dir.join("target.png");
    std::fs::create_dir(&target).unwrap();
    let mut h = Headless::trusted_local();
    h.session.open_document(credentialed(), None);
    h.set_renderer(Some(Box::new(DiagnosingRenderer { diagnostics: Vec::new() })));

    let opts = photocraft_io::ExportOptions { document_save: true, ..Default::default() };
    let res = h.save(None, Some(&target), Some("png"), &opts);
    assert!(res.is_err(), "a write over a folder must fail: {res:?}");
    let diagnostics = h.drain_diagnostics();
    assert!(!says_saved_without_them(&diagnostics), "{diagnostics:?}");
    assert!(diagnostics.iter().any(|d| d.contains("failed write")), "renderer diagnostics are kept: {diagnostics:?}");

    // Without a store of its own, the caller hears the renderer's diagnostics, and not that warning either.
    let mut renderer = DiagnosingRenderer { diagnostics: Vec::new() };
    let res = photocraft_automation::files::save_with_renderer(&credentialed(), &target, Some("png"), &opts, None, Some(&mut renderer));
    assert!(res.is_err(), "{res:?}");
    let diagnostics = photocraft_io::BandRenderer::drain_diagnostics(&mut renderer);
    assert!(!says_saved_without_them(&diagnostics), "{diagnostics:?}");
    assert!(diagnostics.iter().any(|d| d.contains("failed write")), "{diagnostics:?}");
    cleanup(&dir);
}

/// A `CAI ` block that carries Content Credentials: an 8-byte header, then a C2PA manifest store superbox (`jumb`, its
/// `jumd` description with the store's type and the label `c2pa`, then content). Not the descriptor form Photoshop
/// writes; a PSD save keeps either form.
fn cai_block() -> Vec<u8> {
    let mut jumd = b"jumd".to_vec();
    jumd.extend_from_slice(&[0x63, 0x32, 0x70, 0x61, 0x00, 0x11, 0x00, 0x10, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
    jumd.push(0x03);
    jumd.extend_from_slice(b"c2pa\0");
    let jumd_len = (jumd.len() + 4) as u32;
    let mut out = vec![0, 0, 0, 3, 0, 0, 0, 0];
    out.extend_from_slice(&(8 + jumd_len + 64).to_be_bytes());
    out.extend_from_slice(b"jumb");
    out.extend_from_slice(&jumd_len.to_be_bytes());
    out.extend_from_slice(&jumd);
    out.extend(std::iter::repeat_n(0x5a, 64));
    out
}

/// A credentialed document that still holds the manifest store it was opened with (#16839).
fn keeping_its_store() -> Document {
    let mut doc = credentialed();
    doc.metadata.psd_global_blocks.push((*b"8BIM", *b"CAI ", std::sync::Arc::new(cai_block())));
    assert!(photocraft_io::carries_content_credentials(&doc));
    doc
}

fn says_either_warning(diagnostics: &[String]) -> bool {
    diagnostics.iter().any(|d| d == photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED || d == photocraft_io::CONTENT_CREDENTIALS_NOT_UPDATED)
}

/// A PSD save of a document that keeps its manifest store says the file keeps the credentials it was opened with; a
/// write that fails says neither that nor that they could not be attached, through the workspace and the local path.
#[test]
fn a_failed_psd_write_does_not_say_the_file_keeps_its_credentials() {
    let opts = photocraft_io::ExportOptions { document_save: true, ..Default::default() };
    let dir = tmp("psd-blocked");
    let root = dir.join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("blocked"), b"a file, not a folder").unwrap();
    let workspace = AuthorizedWorkspace::new(Some(&root), Some(&root)).expect("authorized workspace");
    let mut h = Headless::with_workspace(workspace);
    h.session.open_document(keeping_its_store(), None);
    h.set_renderer(Some(Box::new(DiagnosingRenderer { diagnostics: Vec::new() })));
    let saved = h.save(None, Some(&root.join("kept.psd")), Some("psd"), &opts).unwrap();
    assert!(saved["warnings"].as_array().unwrap().iter().any(|w| w == photocraft_io::CONTENT_CREDENTIALS_NOT_UPDATED), "{saved}");
    h.drain_diagnostics();
    let res = h.save(None, Some(&root.join("blocked").join("a.psd")), Some("psd"), &opts);
    assert!(res.is_err(), "a write under a file must fail: {res:?}");
    let diagnostics = h.drain_diagnostics();
    assert!(!says_either_warning(&diagnostics), "{diagnostics:?}");
    drop(h);

    // A folder at the destination makes the local write fail after encoding.
    let target = dir.join("target.psd");
    std::fs::create_dir(&target).unwrap();
    let mut h = Headless::trusted_local();
    h.session.open_document(keeping_its_store(), None);
    h.set_renderer(Some(Box::new(DiagnosingRenderer { diagnostics: Vec::new() })));
    let res = h.save(None, Some(&target), Some("psd"), &opts);
    assert!(res.is_err(), "a write over a folder must fail: {res:?}");
    let diagnostics = h.drain_diagnostics();
    assert!(!says_either_warning(&diagnostics), "{diagnostics:?}");

    let mut renderer = DiagnosingRenderer { diagnostics: Vec::new() };
    let res = photocraft_automation::files::save_with_renderer(&keeping_its_store(), &target, Some("psd"), &opts, None, Some(&mut renderer));
    assert!(res.is_err(), "{res:?}");
    let diagnostics = photocraft_io::BandRenderer::drain_diagnostics(&mut renderer);
    assert!(!says_either_warning(&diagnostics), "{diagnostics:?}");
    drop(h);
    cleanup(&dir);
}
