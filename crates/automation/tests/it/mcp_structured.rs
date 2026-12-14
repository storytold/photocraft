//! `session_list` and `jobs_list` return their JSON object as `structuredContent` next to the
//! text block, and publish an output schema (#18356). Driven over the line transport under
//! each protocol version a client may speak.
use photocraft_automation::PhotocraftMcp;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

struct Wire {
    input: DuplexStream,
    lines: Lines<BufReader<DuplexStream>>,
    next_id: u64,
}

impl Wire {
    async fn start(version: &str) -> Wire {
        let (input, server_in) = tokio::io::duplex(1 << 20);
        let (server_out, output) = tokio::io::duplex(1 << 20);
        tokio::spawn(PhotocraftMcp::headless().serve_io(server_in, server_out));
        let mut wire = Wire { input, lines: BufReader::new(output).lines(), next_id: 1 };
        let init = json!({"protocolVersion": version, "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}});
        wire.request("initialize", init).await;
        wire.input.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n").await.unwrap();
        wire
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.input.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        let reply = tokio::time::timeout(std::time::Duration::from_secs(60), self.lines.next_line()).await.unwrap().unwrap().unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(reply["id"], id, "{reply}");
        reply["result"].clone()
    }

    async fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments})).await
    }
}

fn text_json(result: &Value) -> Value {
    let text = result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("no text block: {result}"));
    serde_json::from_str(text).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn session_and_job_replies_carry_structured_content_that_matches_the_text() {
    for version in ["2025-06-18", "2025-11-25"] {
        let mut wire = Wire::start(version).await;

        let empty = wire.call("session_list", json!({})).await;
        assert_eq!(empty["structuredContent"]["documents"], json!([]), "{version}: {empty}");
        assert_eq!(empty["structuredContent"]["active"], Value::Null, "{version}");

        wire.call("doc_new", json!({"width": 64, "height": 48})).await;
        let session = wire.call("session_list", json!({})).await;
        assert_ne!(session["isError"], json!(true), "{session}");
        assert_eq!(session["structuredContent"], text_json(&session), "{version}: the two copies agree");
        assert_eq!(session["structuredContent"]["documents"].as_array().map(Vec::len), Some(1), "{version}");
        assert_eq!(session["structuredContent"]["active"], 0, "{version}");

        // A job that ends in `jobs_list` carries the same fields in both copies.
        wire.call("command_run", json!({"id": "filter.blur.gaussianBlur", "params": {"radius": 2}, "wait": false})).await;
        let mut jobs = Value::Null;
        for _ in 0..600 {
            jobs = wire.call("jobs_list", json!({})).await;
            let ended = jobs["structuredContent"]["jobs"].as_array().is_some_and(|l| !l.is_empty() && l.iter().all(|j| j["state"] != "running"));
            if ended {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(jobs["structuredContent"], text_json(&jobs), "{version}");
        assert_eq!(jobs["structuredContent"]["jobs"][0]["state"], "done", "{version}: {jobs}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn replies_conform_to_the_published_output_schemas() {
    let mut wire = Wire::start("2025-06-18").await;
    let listed = wire.request("tools/list", json!({})).await;
    let tools = listed["tools"].as_array().unwrap();
    let schema_of = |name: &str| tools.iter().find(|t| t["name"] == name).map(|t| t["outputSchema"].clone()).unwrap_or(Value::Null);
    let session_schema = schema_of("session_list");
    let jobs_schema = schema_of("jobs_list");
    assert_eq!(session_schema["type"], "object", "{session_schema}");
    assert_eq!(jobs_schema["type"], "object", "{jobs_schema}");
    // Tools without a published schema keep omitting it.
    assert!(tools.iter().find(|t| t["name"] == "doc_inspect").is_some_and(|t| t.get("outputSchema").is_none_or(Value::is_null)));
    // No `$ref` / `$defs`: strict providers reject them (#1782).
    for schema in [&session_schema, &jobs_schema] {
        assert!(!schema.to_string().contains("$ref") && !schema.to_string().contains("$defs"), "{schema}");
    }

    wire.call("doc_new", json!({"width": 32, "height": 32})).await;
    let session = wire.call("session_list", json!({})).await;
    let reply = &session["structuredContent"];
    for key in session_schema["required"].as_array().unwrap() {
        assert!(reply.get(key.as_str().unwrap()).is_some(), "session reply lacks {key}: {reply}");
    }
    let document = &reply["documents"][0];
    for key in session_schema["properties"]["documents"]["items"]["required"].as_array().unwrap() {
        assert!(document.get(key.as_str().unwrap()).is_some(), "document row lacks {key}: {document}");
    }
    let jobs = wire.call("jobs_list", json!({})).await;
    for key in jobs_schema["required"].as_array().unwrap() {
        assert!(jobs["structuredContent"].get(key.as_str().unwrap()).is_some(), "jobs reply lacks {key}: {jobs}");
    }
}
