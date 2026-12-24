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
    h.handle("engine.execute", json!({"command": "layer.new.layer"})).unwrap();

    let png = h.handle("doc.save", json!({"path": dir.join("a.png").to_str().unwrap()})).unwrap();
    assert!(says_not_attached(&png), "{png}");
    let psd = h.handle("doc.save", json!({"path": dir.join("a.psd").to_str().unwrap()})).unwrap();
    assert!(says_not_attached(&psd), "{psd}");
    // Neither file keeps the setting, so neither becomes the document's file or marks it saved.
    let st = h.session.active().unwrap();
    assert!(st.is_dirty() && st.path.is_none(), "{:?}", st.path);
    let native = h.handle("doc.save", json!({"path": dir.join("a.pcraft").to_str().unwrap()})).unwrap();
    assert!(!says_not_attached(&native), "{native}");
    assert!(!h.session.active().unwrap().is_dirty());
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
