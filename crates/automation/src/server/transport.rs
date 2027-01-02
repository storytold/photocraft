//! Recover malformed JSON lines before passing valid messages to rmcp.
use super::{AutomationError, PhotocraftMcp, ServiceExt, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::time::{Duration, timeout};

/// Inactive MCP stdio processes must not live forever after their client disappears (#3660).
/// A live client can reconnect/restart the process; clean EOF still closes it immediately.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

use crate::security::MAX_REQUEST_BYTES;

/// Read a complete request before allowing any of its bytes to reach rmcp. `lines()`
/// buffers without a limit, while forwarding partial input can make a valid JSON prefix
/// executable at EOF after an oversized suffix is rejected.
async fn bounded_line<R: tokio::io::AsyncRead + Unpin>(source: &mut BufReader<R>, maximum: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    loop {
        let available = source.fill_buf().await?;
        if available.is_empty() {
            if bytes.is_empty() {
                return Ok(None);
            }
            return Ok(Some(bytes));
        }
        let newline = available.iter().position(|&byte| byte == b'\n');
        let length = newline.map_or(available.len(), |at| at + 1);
        if length > maximum.saturating_sub(bytes.len()) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("request exceeds {maximum} bytes")));
        }
        bytes.extend_from_slice(&available[..length]);
        source.consume(length);
        if newline.is_some() {
            bytes.pop();
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
            return Ok(Some(bytes));
        }
    }
}

impl PhotocraftMcp {
    /// Serve a JSON-lines stream. A malformed line receives -32700/id:null; the next line
    /// is still handled. A single writer serializes parse errors and SDK responses.
    pub async fn serve_io(
        self,
        input: impl tokio::io::AsyncRead + Unpin + Send + 'static,
        output: impl tokio::io::AsyncWrite + Unpin + Send + 'static,
    ) -> Result<(), AutomationError> {
        // The real CLI process test exercises stdio with its pipe held open.
        // Only debug binaries honor this short test deadline; release keeps 30 minutes.
        #[cfg(debug_assertions)]
        let idle = std::env::var("PHOTOCRAFT_MCP_TEST_IDLE_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|millis| (10..=30 * 60 * 1000).contains(millis))
            .map(Duration::from_millis)
            .unwrap_or(IDLE_TIMEOUT);
        #[cfg(not(debug_assertions))]
        let idle = IDLE_TIMEOUT;
        self.serve_io_with_idle(input, output, idle).await
    }

    async fn serve_io_with_idle(
        self,
        input: impl tokio::io::AsyncRead + Unpin + Send + 'static,
        output: impl tokio::io::AsyncWrite + Unpin + Send + 'static,
        idle: Duration,
    ) -> Result<(), AutomationError> {
        let (mut to_service, service_in) = tokio::io::duplex(1 << 20);
        let (service_out, from_service) = tokio::io::duplex(1 << 20);
        let (errors, mut error_rx) = tokio::sync::mpsc::channel::<String>(16);
        // Raised when the writer ends. Replies can no longer reach the client then, so the
        // reader must stop accepting requests instead of running edits nobody can see.
        let reply_path_closed = std::sync::Arc::new(tokio::sync::Notify::new());
        let reader_stop = reply_path_closed.clone();
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(input);
            loop {
                // EOF may never arrive if a dead client leaves a pipe open. Count time
                // between incoming requests, not time since the process launched.
                let read = tokio::select! {
                    biased;
                    _ = reader_stop.notified() => break,
                    read = timeout(idle, bounded_line(&mut lines, MAX_REQUEST_BYTES)) => read,
                };
                let line = match read {
                    Ok(Ok(Some(line))) => line,
                    Ok(Ok(None)) | Err(_) => break,
                    Ok(Err(error)) => return Err(error),
                };
                if std::str::from_utf8(&line).is_ok_and(|text| text.trim().is_empty()) {
                    continue;
                }
                // Bytes that are not UTF-8 are malformed JSON too: they get the -32700 reply
                // like any other bad line instead of ending the session.
                match serde_json::from_slice::<Value>(&line) {
                    Ok(_) => {
                        // The service stops reading while it cannot deliver replies to a client that
                        // no longer reads stdout, so these writes need the same deadline.
                        let forwarded = timeout(idle, async {
                            to_service.write_all(&line).await?;
                            to_service.write_all(b"\n").await
                        })
                        .await;
                        match forwarded {
                            Ok(written) => written?,
                            Err(_) => break,
                        }
                    }
                    Err(e) => {
                        let reply = json!({"jsonrpc":"2.0", "id":null, "error":{"code":-32700, "message":format!("parse error: {e}")}});
                        // The error channel fills when the writer is blocked on unread output.
                        if !matches!(timeout(idle, errors.send(reply.to_string())).await, Ok(Ok(()))) {
                            break;
                        }
                    }
                }
            }
            to_service.shutdown().await
        });
        let writer = tokio::spawn(async move {
            let outcome = async {
                let mut output = output;
                let mut replies = BufReader::new(from_service).lines();
                loop {
                    let line = tokio::select! {
                        biased;
                        Some(error) = error_rx.recv() => error,
                        reply = replies.next_line() => match reply? { Some(line) => line, None => break },
                    };
                    // A client that stops reading stdout leaves this write blocked on a full pipe.
                    // Give up after the idle deadline so the session can end; the reply is dropped.
                    let written = timeout(idle, async {
                        output.write_all(format!("{line}\n").as_bytes()).await?;
                        output.flush().await
                    })
                    .await;
                    match written {
                        Ok(result) => result?,
                        Err(_) => break,
                    }
                }
                Ok::<_, std::io::Error>(())
            }
            .await;
            reply_path_closed.notify_one();
            outcome
        });
        let result = match self.serve((service_in, service_out)).await {
            Ok(running) => running.waiting().await.map(|_| ()).map_err(|e| AutomationError::Other(e.to_string())),
            Err(e) => Err(AutomationError::Other(format!("MCP init: {e}"))),
        };
        reader.abort();
        match reader.await {
            Ok(r) => r.map_err(|e| AutomationError::Io(e.to_string()))?,
            Err(e) if !e.is_cancelled() => return Err(AutomationError::Other(e.to_string())),
            Err(_) => {}
        }
        writer.await.map_err(|e| AutomationError::Other(e.to_string()))?.map_err(|e| AutomationError::Io(e.to_string()))?;
        result
    }
}

#[cfg(test)]
mod idle_tests {
    use super::*;

    async fn initialise(client: &mut tokio::io::DuplexStream, replies: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>) {
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}
        }});
        client.write_all(format!("{init}\n").as_bytes()).await.unwrap();
        let reply = timeout(Duration::from_secs(2), replies.next_line()).await.unwrap().unwrap().unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(reply["id"], 1);
        assert!(reply["result"]["serverInfo"]["name"].is_string(), "{reply}");
        client.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n").await.unwrap();
    }

    #[tokio::test]
    async fn orphaned_client_pipe_exits_after_inactivity() {
        // Keep the client end open: the server cannot depend on stdin EOF to exit.
        let (mut client, input) = tokio::io::duplex(4096);
        let (output, responses) = tokio::io::duplex(4096);
        let server = tokio::spawn(PhotocraftMcp::headless().serve_io_with_idle(input, output, Duration::from_millis(250)));
        let mut replies = BufReader::new(responses).lines();
        initialise(&mut client, &mut replies).await;
        let exit = timeout(Duration::from_secs(3), server).await;
        assert!(matches!(&exit, Ok(Ok(Ok(())))), "MCP server did not exit cleanly after inactivity: {exit:?}");
    }

    #[tokio::test]
    async fn client_that_stops_reading_output_does_not_keep_the_server_alive() {
        // The output pipe is smaller than the initialize reply and is never read, so the
        // writer blocks; stdin stays open and the server must still exit after the deadline.
        let (mut client, input) = tokio::io::duplex(4096);
        let (output, _unread) = tokio::io::duplex(16);
        let server = tokio::spawn(PhotocraftMcp::headless().serve_io_with_idle(input, output, Duration::from_millis(250)));
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}
        }});
        client.write_all(format!("{init}\n").as_bytes()).await.unwrap();
        let exit = timeout(Duration::from_secs(3), server).await;
        assert!(matches!(&exit, Ok(Ok(Ok(())))), "MCP server hung on unread output after inactivity: {exit:?}");
    }

    #[tokio::test]
    async fn requests_stop_once_the_reply_path_is_given_up() {
        // Output is never read, so the writer gives up after the deadline. Requests that keep
        // arriving (each one resetting the read deadline) must not keep the session running.
        let (mut client, input) = tokio::io::duplex(4096);
        let (output, _unread) = tokio::io::duplex(16);
        let mut server = tokio::spawn(PhotocraftMcp::headless().serve_io_with_idle(input, output, Duration::from_millis(300)));
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}
        }});
        client.write_all(format!("{init}\n").as_bytes()).await.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut id = 2;
        let exit = loop {
            tokio::select! {
                exit = &mut server => break Some(exit),
                _ = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
            if tokio::time::Instant::now() >= deadline {
                break None;
            }
            // The client end closes once the server stops reading; later writes may fail.
            let _ = client.write_all(format!("{}\n", json!({"jsonrpc":"2.0","id":id,"method":"ping"})).as_bytes()).await;
            id += 1;
        };
        assert!(matches!(&exit, Some(Ok(Ok(())))), "server kept accepting requests after its reply path ended: {exit:?}");
    }

    #[tokio::test]
    async fn parse_error_replies_blocked_on_unread_output_do_not_stop_the_deadline() {
        let (mut client, input) = tokio::io::duplex(1 << 20);
        let (output, _unread) = tokio::io::duplex(16);
        let server = tokio::spawn(PhotocraftMcp::headless().serve_io_with_idle(input, output, Duration::from_millis(250)));
        // More malformed lines than the 16-slot error channel holds, with nobody reading replies.
        client.write_all(&b"not-json\n".repeat(64)).await.unwrap();
        // The session never initialises, so only the exit itself is asserted, not its result.
        let exit = timeout(Duration::from_secs(3), server).await;
        assert!(matches!(&exit, Ok(Ok(_))), "MCP server hung on a full error channel: {exit:?}");
    }

    #[tokio::test]
    async fn incomplete_request_times_out_without_dispatching_its_valid_prefix() {
        let (mut client, input) = tokio::io::duplex(4096);
        let (output, responses) = tokio::io::duplex(4096);
        let mcp = PhotocraftMcp::headless();
        let observer = mcp.clone();
        let server = tokio::spawn(mcp.serve_io_with_idle(input, output, Duration::from_millis(250)));
        let mut replies = BufReader::new(responses).lines();
        initialise(&mut client, &mut replies).await;
        let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"doc_new","arguments":{"width":8,"height":8}}});
        client.write_all(call.to_string().as_bytes()).await.unwrap();
        let exit = timeout(Duration::from_secs(3), server).await;
        assert!(matches!(&exit, Ok(Ok(Ok(())))), "incomplete request did not expire cleanly: {exit:?}");
        let documents = observer.headless_op(|h| Ok(h.session.documents().len())).await.unwrap().unwrap();
        assert_eq!(documents, 0, "an incomplete request must not execute at idle timeout");
    }

    #[tokio::test]
    async fn incoming_lines_reset_the_idle_deadline() {
        let (mut client, input) = tokio::io::duplex(4096);
        let (output, responses) = tokio::io::duplex(4096);
        let server = tokio::spawn(PhotocraftMcp::headless().serve_io_with_idle(input, output, Duration::from_millis(300)));
        let mut replies = BufReader::new(responses).lines();
        initialise(&mut client, &mut replies).await;

        // Even malformed requests count as traffic and still receive a parse error.
        for _ in 0..3 {
            client.write_all(b"not-json\n").await.unwrap();
            let reply = timeout(Duration::from_secs(2), replies.next_line()).await.unwrap().unwrap().unwrap();
            let reply: Value = serde_json::from_str(&reply).unwrap();
            assert_eq!(reply["error"]["code"], -32700);
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(!server.is_finished(), "active transport shut down before its idle deadline");
        }
        let exit = timeout(Duration::from_secs(3), server).await;
        assert!(matches!(&exit, Ok(Ok(Ok(())))), "MCP server did not close after requests stopped: {exit:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_line_accepts_exact_limit_and_final_line() {
        let mut input = BufReader::new(std::io::Cursor::new(b"1234\nlast!".to_vec()));
        assert_eq!(bounded_line(&mut input, 5).await.unwrap().as_deref(), Some(&b"1234"[..]));
        assert_eq!(bounded_line(&mut input, 5).await.unwrap().as_deref(), Some(&b"last!"[..]));
        assert!(bounded_line(&mut input, 5).await.unwrap().is_none());

        let mut oversized_eof = BufReader::new(std::io::Cursor::new(b"longer".to_vec()));
        assert_eq!(bounded_line(&mut oversized_eof, 5).await.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    }

    #[tokio::test]
    async fn oversized_valid_tool_call_never_reaches_dispatch() {
        let initialize = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "admission-test", "version": "1" }
            }
        });
        let mut input = format!("{initialize}\n{}\n", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).into_bytes();
        let call = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "doc_new", "arguments": { "width": 8, "height": 8 } }
        })
        .to_string()
        .into_bytes();
        assert!(call.len() < MAX_REQUEST_BYTES);
        input.extend_from_slice(&call);
        // The valid JSON prefix spans multiple BufReader fills; only its whitespace suffix
        // crosses the byte limit. No part of this line may be forwarded to rmcp.
        input.extend(vec![b' '; MAX_REQUEST_BYTES - call.len()]);
        input.push(b'\n');
        let server = PhotocraftMcp::headless();
        let observer = server.clone();
        let result = tokio::time::timeout(std::time::Duration::from_secs(5), server.serve_io(std::io::Cursor::new(input), tokio::io::sink()))
            .await
            .expect("oversized MCP input should end the session");
        assert!(result.unwrap_err().to_string().contains("request exceeds 1048576 bytes"));
        let documents = observer.headless_op(|h| Ok(h.session.documents().len())).await.unwrap().unwrap();
        assert_eq!(documents, 0, "the oversized tool call must not run");
    }

    async fn next_reply(replies: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>) -> Value {
        let line = tokio::time::timeout(std::time::Duration::from_secs(5), replies.next_line()).await.expect("a reply in time").unwrap().expect("a reply line");
        serde_json::from_str(&line).unwrap()
    }

    #[tokio::test]
    async fn a_line_that_is_not_utf8_gets_a_parse_error_and_the_session_keeps_serving() {
        let (mut client, input) = tokio::io::duplex(1 << 16);
        let (output, replies) = tokio::io::duplex(1 << 16);
        let server = PhotocraftMcp::headless();
        let observer = server.clone();
        let session = tokio::spawn(server.serve_io(input, output));
        let mut replies = BufReader::new(replies).lines();

        let initialize = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "utf8-test", "version": "1"}
        }});
        client.write_all(format!("{initialize}\n").as_bytes()).await.unwrap();
        assert_eq!(next_reply(&mut replies).await["id"], 1);
        client.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n").await.unwrap();

        client.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":\xff\xfe}\n").await.unwrap();
        let error = next_reply(&mut replies).await;
        assert_eq!(error["error"]["code"], -32700, "{error}");
        assert_eq!(error["id"], Value::Null, "{error}");

        let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "doc_new", "arguments": {"width": 8, "height": 8}}});
        client.write_all(format!("{call}\n").as_bytes()).await.unwrap();
        let reply = next_reply(&mut replies).await;
        assert_eq!(reply["id"], 2, "{reply}");
        assert_ne!(reply["result"]["isError"], true, "{reply}");
        let documents = observer.headless_op(|h| Ok(h.session.documents().len())).await.unwrap().unwrap();
        assert_eq!(documents, 1, "the call after the bad line must run");

        drop(client);
        session.await.unwrap().unwrap();
    }
}
