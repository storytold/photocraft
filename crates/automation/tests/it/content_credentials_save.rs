//! Content Credentials on a document (#16838) through the headless server: `doc.save` and the MCP `doc_save` tool are
//! document saves, so a document with the credentials on says they could not be attached, as the desktop Save does. A
//! `.pcraft` save keeps the flag and says nothing, and `doc_export` is an export, which says nothing either.

use photocraft_automation::{Headless, PhotocraftMcp};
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
    std::fs::remove_dir_all(dir).unwrap();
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
    std::fs::remove_dir_all(dir).unwrap();
}
