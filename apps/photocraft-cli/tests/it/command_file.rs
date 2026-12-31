//! Remote command-file behavior, including preflight and uncertain mutation outcomes.
use photocraft_automation::security::{AuthStep, ServerHandshake, replace_token_file};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output};
use std::time::Duration;

struct Fixture {
    dir: tempfile::TempDir,
    /// The token in the fixture's token file, which the fixture's server must hold.
    token: String,
}
impl Fixture {
    fn new(script: &str) -> Self {
        let dir = tempfile::Builder::new().prefix("pc-command-file-").tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join("script.jsonl"), script).unwrap();
        // The app's own owner-only path: on Windows a client refuses a token file others can reach.
        let token = replace_token_file(&path.join("token")).unwrap();
        Self { dir, token }
    }
    fn command(&self, port: u16, token_flag: &str) -> Command {
        let mut command = super::command();
        command
            .env_remove("PHOTOCRAFT_CONTROL_TOKEN")
            .env_remove("PHOTOCRAFT_CONTROL_TOKEN_FILE")
            .args(["run", "--control", &port.to_string(), token_flag])
            .arg(self.dir.path().join("token"))
            .arg(self.dir.path().join("script.jsonl"));
        command
    }
    fn run(&self, port: u16) -> Output {
        self.command(port, "--control-token-file").output().unwrap()
    }
}
fn read(reader: &mut BufReader<TcpStream>) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}
fn reply(reader: &mut BufReader<TcpStream>, request: &Value, result: Value) {
    writeln!(reader.get_mut(), "{}", json!({"id":request["id"],"ok":true,"result":result})).unwrap();
}
fn accept(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("CLI did not connect to fixture: {error}"),
        }
    }
}

fn auth_challenge(listener: &TcpListener, token: &str) -> (BufReader<TcpStream>, ServerHandshake) {
    let stream = accept(listener);
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut reader = BufReader::new(stream);
    let mut handshake = ServerHandshake::new();
    let (response, step) = handshake.reply(&read(&mut reader).to_string(), token);
    assert_eq!(step, AuthStep::Challenged);
    writeln!(reader.get_mut(), "{response}").unwrap();
    (reader, handshake)
}

fn auth(listener: &TcpListener, token: &str) -> BufReader<TcpStream> {
    let (mut reader, mut handshake) = auth_challenge(listener, token);
    let (response, step) = handshake.reply(&read(&mut reader).to_string(), token);
    assert_eq!(step, AuthStep::Authenticated);
    writeln!(reader.get_mut(), "{response}").unwrap();
    reader
}

#[test]
fn sequential_commands_capture_typed_values_and_escape_dollars() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new(
        "{\"command\":\"layer.new.layer\",\"saveAs\":\"ink\"}\n{\"command\":\"layer.rename\",\"params\":{\"layer\":\"$ink/id\",\"nested\":[\"$ink/visible\",{\"literal\":\"$$ink\",\"value\":\"$ink/a~1b/~0x/1\"}],\"whole\":\"$ink\"}}\n",
    );
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let first = read(&mut reader);
        assert_eq!(first["method"], "engine.execute");
        assert_eq!(first["params"]["command"], "layer.new.layer");
        reply(&mut reader, &first, json!({"id":42,"visible":true,"a/b":{"~x":[null,7]}}));
        let second = read(&mut reader);
        assert_eq!(
            second["params"]["params"],
            json!({"layer":42,"nested":[true,{"literal":"$ink","value":7}],"whole":{"id":42,"visible":true,"a/b":{"~x":[null,7]}}})
        );
        reply(&mut reader, &second, json!({"done":true}));
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let results: Vec<Value> = String::from_utf8(output.stdout).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).collect();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["result"]["id"], 42);
    assert_eq!(results[1]["result"]["done"], true);
}

#[test]
fn invalid_scripts_are_rejected_before_connecting_or_mutating() {
    let cases = [
        ("", "empty"),
        ("[]", "command object"),
        ("{", "invalid JSON"),
        ("{\"command\":4}", "nonempty string"),
        ("{\"command\":\"x\",\"params\":[]}", "params must be an object"),
        ("{\"command\":\"x\",\"extra\":1}", "only command"),
        ("{\"command\":\"x\",\"params\":{\"layer\":\"$later\"},\"saveAs\":\"later\"}", "forward capture"),
        ("{\"command\":\"x\",\"saveAs\":\"a\"}\n{\"command\":\"y\",\"saveAs\":\"a\"}", "duplicate capture"),
        ("{\"command\":\"x\",\"saveAs\":\"a\"}\n{\"command\":\"y\",\"params\":{\"x\":\"$a/~2\"}}", "pointer escapes"),
        ("{\"command\":\"x\"}\n\n", "line 2"),
    ];
    for (script, expected) in cases {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let output = Fixture::new(script).run(listener.local_addr().unwrap().port());
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(expected), "{error}");
        assert!(listener.accept().is_err(), "preflight opened a connection");
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn lost_reply_stops_without_resending_mutation() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"first\"}\n{\"command\":\"second\"}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let request = read(&mut reader);
        assert_eq!(request["params"]["command"], "first");
        drop(reader);
        listener
    });
    let output = fixture.run(port);
    let listener = server.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("line 1") && error.contains("may have completed"), "{error}");
}

#[test]
fn command_refusal_stops_before_next_command() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"first\"}\n{\"command\":\"second\"}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let first = read(&mut reader);
        assert_eq!(first["params"]["command"], "first");
        writeln!(reader.get_mut(), "{}", json!({"id":first["id"],"ok":false,"error":"synthetic command refusal"})).unwrap();
        let mut line = String::new();
        assert_eq!(reader.read_line(&mut line).unwrap(), 0, "CLI sent another request after the refusal");
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("line 1: server rejected command"), "{error}");
}

#[test]
fn command_refusal_does_not_echo_remote_text_and_warns_of_partial_work() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"first\"}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let request = read(&mut reader);
        writeln!(reader.get_mut(), "{}", json!({"id":request["id"],"ok":false,"error":"synthetic-sensitive-message"})).unwrap();
        let mut line = String::new();
        assert_eq!(reader.read_line(&mut line).unwrap(), 0);
    });
    let output = fixture.run(port);
    server.join().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(error.contains("line 1: server rejected") && error.contains("part of its work"), "{error}");
    assert!(!error.contains("synthetic-sensitive-message"), "{error}");
}

#[test]
fn auth_refusal_does_not_send_commands_or_echo_remote_secrets() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"first\"}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let (mut reader, mut handshake) = auth_challenge(&listener, &token);
        let request = read(&mut reader);
        // The app holds another token, so the client's proof is refused.
        let (reply, step) = handshake.reply(&request.to_string(), &"b".repeat(64));
        assert_eq!(step, AuthStep::Rejected);
        let mut value = reply;
        value["error"] = json!("synthetic-sensitive-message");
        writeln!(reader.get_mut(), "{value}").unwrap();
        let mut line = String::new();
        assert_eq!(reader.read_line(&mut line).unwrap(), 0, "a command followed a refused authentication");
    });
    let output = fixture.run(port);
    server.join().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(error.contains("authentication was refused") && error.contains("--control-token-file") && error.contains("no command was sent"), "{error}");
    assert!(!error.contains("line 1") && !error.contains("synthetic-sensitive-message"), "{error}");
}

fn refuse_with_code(reader: &mut BufReader<TcpStream>, method: &str, mut refusal: Value) {
    let request = read(reader);
    assert_eq!(request["method"], method);
    refusal["id"] = request["id"].clone();
    refusal["ok"] = json!(false);
    refusal["error"] = json!("private-message");
    writeln!(reader.get_mut(), "{refusal}").unwrap();
    assert_eq!(reader.read_line(&mut String::new()).unwrap(), 0, "another request followed a refusal");
}

#[test]
fn coded_challenge_refusal_hides_the_listener_message() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let stream = accept(&listener);
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        refuse_with_code(&mut BufReader::new(stream), "auth.challenge", json!({"errorCode": "invalid_parameters"}));
    });
    let output = Fixture::new(r#"{"command":"first"}"#).run(port);
    server.join().unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("refused challenge authentication") && !error.contains("private-message"), "{error}");
}

#[test]
fn coded_proof_refusal_stops_before_any_command() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new(r#"{"command":"first"}"#);
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let (mut reader, _) = auth_challenge(&listener, &token);
        refuse_with_code(&mut reader, "auth", json!({"errorCode": "invalid_parameters"}));
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("authentication was refused") && error.contains("no command was sent"), "{error}");
    assert!(!error.contains("line 1") && !error.contains("private-message"), "{error}");
}

#[test]
fn coded_command_refusal_keeps_the_line_and_hides_the_reply() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"first\"}\n{\"command\":\"second\"}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let first = read(&mut reader);
        reply(&mut reader, &first, json!({}));
        let refusal = json!({
            "errorCode": "budget_exceeded", "reason": "private-reason", "result": {"file": "private-result"},
            "required": 987654, "hardLimit": 456789
        });
        refuse_with_code(&mut reader, "engine.execute", refusal);
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("line 2: server rejected command"), "{error}");
    for field in ["private-message", "private-reason", "private-result", "987654", "456789"] {
        assert!(!error.contains(field) && !String::from_utf8_lossy(&output.stdout).contains(field), "{error}");
    }
}

#[test]
fn coded_poll_refusal_hides_the_reply_and_identifies_the_job() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new(r#"{"command":"filter.blur.gaussianBlur"}"#);
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let start = read(&mut reader);
        reply(&mut reader, &start, json!({"job": 7, "pending": true}));
        refuse_with_code(&mut reader, "jobs.list", json!({"errorCode": "command_disabled", "reason": "private-reason"}));
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("line 1") && error.contains("lost track of job 7"), "{error}");
    assert!(!error.contains("private-message") && !error.contains("private-reason"), "{error}");
}

#[test]
fn a_batch_with_file_errors_does_not_stop_the_script_as_local_run_does() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"file.automate.batch\"}\n{\"command\":\"second\"}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let first = read(&mut reader);
        assert_eq!(first["params"]["command"], "file.automate.batch");
        reply(&mut reader, &first, json!({"files": ["a.png"], "errors": [{"file": "b.png", "error": "cannot decode"}]}));
        let second = read(&mut reader);
        assert_eq!(second["params"]["command"], "second");
        reply(&mut reader, &second, json!({}));
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8(output.stdout).unwrap().lines().count(), 2);
}

#[test]
fn a_nested_failure_prints_the_completed_step_and_says_it_ran() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"actions.play\"}\n{\"command\":\"second\"}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let first = read(&mut reader);
        reply(&mut reader, &first, json!({"action": "a", "failed": {"step": 0, "error": "synthetic step failure"}}));
        let mut line = String::new();
        assert_eq!(reader.read_line(&mut line).unwrap(), 0, "a command followed a nested failure");
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("line 1") && error.contains("synthetic step failure") && error.contains("completed"), "{error}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("synthetic step failure"), "the completed step's result is printed");
}

#[test]
fn captured_results_share_one_budget_for_the_script() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let big = "x".repeat(3 * 1024 * 1024);
    let script = (0..3).map(|i| json!({"command": "first", "saveAs": format!("c{i}")}).to_string()).collect::<Vec<_>>().join("\n");
    let fixture = Fixture::new(&script);
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        for _ in 0..3 {
            let request = read(&mut reader);
            reply(&mut reader, &request, json!({ "blob": big }));
        }
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("line 3") && error.contains("captured results exceed") && error.contains("completed"), "{error}");
    assert_eq!(String::from_utf8_lossy(&output.stdout).lines().count(), 3, "the step that went over its budget is still printed");
}

#[test]
fn a_registered_command_runs_as_a_polled_job_and_is_started_once() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"filter.blur.gaussianBlur\",\"params\":{\"radius\":4}}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let start = read(&mut reader);
        assert_eq!(start["method"], "engine.execute");
        assert_eq!(start["params"]["wait"], false);
        reply(&mut reader, &start, json!({"job": 7, "pending": true}));
        let first_poll = read(&mut reader);
        assert_eq!(first_poll["method"], "jobs.list");
        reply(&mut reader, &first_poll, json!({"jobs": [{"id": 7, "state": "running", "progress": 0.5}]}));
        let second_poll = read(&mut reader);
        reply(&mut reader, &second_poll, json!({"jobs": [{"id": 6, "state": "done"}, {"id": 7, "state": "done", "result": {"changed": true}}]}));
        let mut line = String::new();
        assert_eq!(reader.read_line(&mut line).unwrap(), 0, "the start was sent again");
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let printed: Value = serde_json::from_str(String::from_utf8(output.stdout).unwrap().lines().next().unwrap()).unwrap();
    assert_eq!(printed["result"], json!({"changed": true}));
}

#[test]
fn a_cancelled_batch_job_prints_its_partial_result_and_stops_the_script() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"file.automate.batch\"}\n{\"command\":\"second\"}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let start = read(&mut reader);
        assert_eq!(start["params"]["wait"], false);
        reply(&mut reader, &start, json!({"job": 7, "pending": true}));
        let poll = read(&mut reader);
        let partial = json!({"files": ["a.png"], "cancelled": true});
        reply(&mut reader, &poll, json!({"jobs": [{"id": 7, "state": "cancelled", "errorCode": "cancelled", "result": partial}]}));
        let mut line = String::new();
        assert_eq!(reader.read_line(&mut line).unwrap(), 0, "a command followed a cancelled Batch");
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("line 1") && error.contains("Batch was cancelled") && error.contains("completed"), "{error}");
    assert!(!error.contains("server rejected"), "{error}");
    let printed: Value = serde_json::from_str(String::from_utf8(output.stdout).unwrap().lines().next().unwrap()).unwrap();
    assert_eq!(printed["result"]["files"], json!(["a.png"]));
}

#[test]
fn a_cancelled_save_images_job_prints_its_partial_result_and_stops_the_script() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"file.rawSaveImages\"}\n{\"command\":\"second\"}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let start = read(&mut reader);
        assert_eq!(start["params"]["wait"], false);
        reply(&mut reader, &start, json!({"job": 7, "pending": true}));
        let poll = read(&mut reader);
        let partial = json!({"files": ["a.jpg"], "errors": [], "cancelled": true});
        reply(&mut reader, &poll, json!({"jobs": [{"id": 7, "state": "cancelled", "errorCode": "cancelled", "result": partial}]}));
        let mut line = String::new();
        assert_eq!(reader.read_line(&mut line).unwrap(), 0, "a command followed a cancelled Save Images");
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("line 1") && error.contains("Save Images was cancelled") && error.contains("completed"), "{error}");
    assert!(!error.contains("server rejected"), "{error}");
    let printed: Value = serde_json::from_str(String::from_utf8(output.stdout).unwrap().lines().next().unwrap()).unwrap();
    assert_eq!(printed["result"]["files"], json!(["a.jpg"]));
}

#[test]
fn missing_token_lists_only_remote_run_options_before_connecting() {
    let fixture = Fixture::new(r#"{"command":"first"}"#);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let output = super::command()
        .env_remove("PHOTOCRAFT_CONTROL_TOKEN")
        .env_remove("PHOTOCRAFT_CONTROL_TOKEN_FILE")
        .args(["run", "--control", &listener.local_addr().unwrap().port().to_string()])
        .arg(fixture.dir.path().join("script.jsonl"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("--control-token-file") && error.contains("--token-file"), "{error}");
    assert!(error.split_whitespace().any(|word| word == "PHOTOCRAFT_CONTROL_TOKEN") && error.contains("PHOTOCRAFT_CONTROL_TOKEN_FILE"), "{error}");
    assert!(!error.contains("--control-token,") && !error.contains("bridge mode"), "{error}");
}

#[test]
fn a_token_and_a_token_file_together_are_a_usage_error() {
    let fixture = Fixture::new("{\"command\":\"first\"}");
    let output = fixture.command(1, "--control-token-file").env("PHOTOCRAFT_CONTROL_TOKEN", &fixture.token).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("PHOTOCRAFT_CONTROL_TOKEN") && error.contains("cannot be used with"), "{error}");
}

#[test]
fn missing_result_pointer_stops_before_next_command() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = Fixture::new("{\"command\":\"first\",\"saveAs\":\"a\"}\n{\"command\":\"next\",\"params\":{\"layer\":\"$a/missing\"}}");
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let request = read(&mut reader);
        reply(&mut reader, &request, json!({}));
        let mut line = String::new();
        assert_eq!(reader.read_line(&mut line).unwrap(), 0);
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("line 2: JSON pointer does not exist"));
}

#[test]
fn connection_failure_and_unknown_flags_remain_actionable() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let output = Fixture::new("{\"command\":\"first\"}").run(port);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("request was not sent"), "{error}");
    let output = super::command().args(["run", "--control", "1", "--typo"]).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--typo"));
}

#[test]
fn remote_run_requires_a_script() {
    let output = super::command().args(["run", "--control", "1"]).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("<FILE>"));
}

#[test]
fn remote_flags_do_not_silently_change_local_run_behavior() {
    for flags in [
        vec!["--control", "1", "--new", "{}"],
        vec!["--token-file", "missing"],
        vec!["--control", "0"],
        vec!["--control", "1", "--control", "2"],
        vec!["--control", "1", "--cmd", "file.new"],
        vec!["--control", "1", "--params", "{}"],
        vec!["--control", "1", "--out", "result.png"],
        vec!["--control", "1", "--format", "png"],
        vec!["--control", "1", "--quality", "50"],
        vec!["--control", "1", "--tiff-pyramid"],
        vec!["--control", "1", "--gpu"],
        vec!["--control", "1", "--no-gpu"],
        vec!["--control", "1", "--scratch-dir", "."],
        vec!["--control", "1", "--no-system-fonts"],
        vec!["--control", "1", "--in-place"],
        vec!["--control", "1", "--approve-high-memory"],
    ] {
        let output = super::command().arg("run").args(flags).arg("missing.jsonl").output().unwrap();
        assert!(!output.status.success());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("cannot open"));
    }
}

#[test]
fn scripts_and_lines_have_bounded_read_budgets() {
    for script in [" ".repeat(8 * 1024 * 1024 + 1), format!("{{\"command\":\"x\",\"params\":{{\"text\":\"{}\"}}}}", "x".repeat(256 * 1024))] {
        let output = Fixture::new(&script).run(1);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("budget"));
    }
}

#[test]
fn remote_mode_ignores_unused_gpu_environment_and_accepts_token_file_alias() {
    let fixture = Fixture::new("not valid JSON");
    for flag in ["--control-token-file", "--token-file"] {
        let output = fixture.command(1, flag).env("PHOTOCRAFT_GPU", "not-a-local-gpu-policy").env("PHOTOCRAFT_NO_SYSTEM_FONTS", "1").output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("invalid JSON"), "{error}");
        assert!(!error.contains("PHOTOCRAFT_GPU"), "{error}");
    }
}

#[test]
fn library_remote_run_returns_an_error_in_an_async_host() {
    let fixture = Fixture::new(r#"{"command":"first"}"#);
    let args: Vec<_> = fixture.command(1, "--control-token-file").get_args().map(std::ffi::OsStr::to_os_string).collect();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(photocraft_cli::run(args, &mut out, &mut err), 1);
        assert!(String::from_utf8(err).unwrap().contains("Tokio runtime"));
        assert!(out.is_empty());
    });
}

#[test]
fn an_overdeep_capture_stops_before_the_next_command() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut params = json!("$saved");
    for _ in 0..64 {
        params = json!({"nested": params});
    }
    let script = format!("{}\n{}\n", json!({"command":"first", "saveAs":"saved"}), json!({"command":"next", "params":params}));
    let fixture = Fixture::new(&script);
    let token = fixture.token.clone();
    let server = std::thread::spawn(move || {
        let mut reader = auth(&listener, &token);
        let request = read(&mut reader);
        reply(&mut reader, &request, json!({"value": 7}));
        let mut line = String::new();
        assert_eq!(reader.read_line(&mut line).unwrap(), 0, "an overdeep second command must not be dispatched");
    });
    let output = fixture.run(port);
    server.join().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("script line 2: params exceed nesting limit 64"));
}
