//! PhotoCraft's challenge-authenticated desktop control channel and app lifecycle.

use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use craft_control_protocol::{new_token, reply_result, valid_token};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use tempfile::NamedTempFile;

use crate::TestResult;
use crate::harness::{Case, ChildProcess, ensure};

const READY_TIMEOUT: Duration = Duration::from_secs(25);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);
const EXIT_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_REPLY: u64 = 8 * 1024 * 1024;

pub(crate) type Point = [i32; 2];
pub(crate) type Pixel = [f64; 4];

pub(crate) struct Desktop {
    process: ChildProcess,
    control: Control,
    _token_file: NamedTempFile,
}

impl Desktop {
    pub(crate) fn start(case: &Case, documents: &Path, log_name: &str) -> TestResult<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let token = new_token().ok_or("could not generate a desktop control token")?;
        let mut token_file = NamedTempFile::new_in(case.work())?;
        token_file.write_all(token.as_bytes())?;
        token_file.flush()?;
        let log = File::create(case.evidence().join(log_name))?;
        let mut launch = Command::new(case.desktop_executable()?);
        launch
            .args(["--new-instance", "--control"])
            .arg(address.port().to_string())
            .arg("--control-token-file")
            .arg(token_file.path())
            .arg("--automation-read-root")
            .arg(documents)
            .arg("--automation-write-root")
            .arg(documents)
            .envs(case.app_env())
            .env("PHOTOCRAFT_LOCALE", "en")
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);

        // The app needs to bind the same address itself. Verify its proof before sending requests.
        drop(listener);
        let mut process = ChildProcess(launch.spawn()?);
        let connection = connect(&mut process, address)?;
        connection.set_nodelay(true)?;
        connection.set_read_timeout(Some(REQUEST_TIMEOUT))?;
        connection.set_write_timeout(Some(REQUEST_TIMEOUT))?;
        let mut control = Control { stream: BufReader::new(connection), sequence: 0 };
        control.authenticate(&token)?;
        Ok(Self { process, control, _token_file: token_file })
    }

    pub(crate) fn call(&mut self, method: &str, params: Value) -> TestResult<Value> {
        self.control.call(method, params)
    }

    pub(crate) fn engine(&mut self, command: &str, params: Value) -> TestResult<Value> {
        self.call("engine.execute", json!({"command": command, "params": params})).map_err(|error| format!("{command}: {error}").into())
    }

    pub(crate) fn menu(&mut self, id: &str) -> TestResult<Value> {
        self.call("ui.menu.invoke", json!({"id": id}))
    }

    pub(crate) fn open(&mut self, name: &str) -> TestResult<Value> {
        self.call("app.open", json!({"path": name}))
    }

    pub(crate) fn save(&mut self, name: &str) -> TestResult<Value> {
        self.call("app.save", json!({"path": name}))
    }

    pub(crate) fn wait_for_document(&mut self, name: Option<&str>) -> TestResult<Value> {
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        while Instant::now() < deadline {
            let state = self.call("ui.inspect", json!({}))?;
            if state["dialogs"].as_array().is_some_and(Vec::is_empty) {
                let ready = match name {
                    None => state.get("document") == Some(&Value::Null),
                    Some(name) => state["document"]["historySource"]["name"] == name && !canvas(&state).is_null(),
                };
                if ready {
                    return Ok(state);
                }
            }
            thread::sleep(Duration::from_millis(80));
        }
        Err(format!("desktop did not show {}", name.unwrap_or("an empty workspace")).into())
    }

    pub(crate) fn sample<const N: usize>(&mut self, points: [Point; N]) -> TestResult<[Pixel; N]> {
        let mut pixels = [[0.0; 4]; N];
        for (pixel, [x, y]) in pixels.iter_mut().zip(points) {
            *pixel = serde_json::from_value(self.engine("document.pixel", json!({"x": x, "y": y}))?)?;
        }
        Ok(pixels)
    }

    pub(crate) fn finish(mut self) -> TestResult<()> {
        self.call("app.quit", json!({}))?;
        let status = self.process.wait(EXIT_TIMEOUT)?;
        ensure(status.success(), format!("PhotoCraft did not exit cleanly: {status}"))
    }

    pub(crate) fn force_stop(mut self) -> TestResult<()> {
        ensure(self.process.0.try_wait()?.is_none(), "PhotoCraft exited before the simulated crash")?;
        self.process.0.kill()?;
        let status = self.process.wait(EXIT_TIMEOUT)?;
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            ensure(status.signal() == Some(9), format!("PhotoCraft was not force-stopped: {status}"))
        }
        #[cfg(not(unix))]
        ensure(!status.success(), format!("PhotoCraft was not force-stopped: {status}"))
    }
}

pub(crate) fn canvas(state: &Value) -> &Value {
    let name = format!("canvas.{}", state["session"]["active"]);
    &state["rects"][name]
}

fn connect(process: &mut ChildProcess, address: SocketAddr) -> TestResult<TcpStream> {
    let deadline = Instant::now() + READY_TIMEOUT;
    while Instant::now() < deadline {
        if let Some(status) = process.0.try_wait()? {
            return Err(format!("desktop exited before opening control: {status}").into());
        }
        match TcpStream::connect_timeout(&address, Duration::from_millis(250)) {
            Ok(connection) => return Ok(connection),
            Err(error) if error.kind() == ErrorKind::ConnectionRefused => thread::sleep(Duration::from_millis(50)),
            Err(error) => return Err(error.into()),
        }
    }
    Err("the desktop control listener was not ready".into())
}

struct Control {
    stream: BufReader<TcpStream>,
    sequence: u64,
}

impl Control {
    fn authenticate(&mut self, token: &str) -> TestResult<()> {
        let client_nonce = new_token().ok_or("could not generate a desktop control nonce")?;
        let challenge = self.call("auth.challenge", json!({"clientNonce": client_nonce}))?;
        let server_nonce = challenge["serverNonce"].as_str().filter(|nonce| valid_token(nonce)).ok_or("unexpected challenge nonce")?;
        let server_proof = hex::decode(challenge["serverProof"].as_str().ok_or("missing desktop proof")?)?;
        let proof = |role| -> TestResult<Hmac<Sha256>> {
            let mut mac = Hmac::<Sha256>::new_from_slice(token.as_bytes())?;
            mac.update(format!("photocraft-control-v1 {role}\n{client_nonce}\n{server_nonce}").as_bytes());
            Ok(mac)
        };
        proof("server")?.verify_slice(&server_proof).map_err(|_| "the listener did not authenticate as the test app")?;
        self.call("auth", json!({"proof": hex::encode(proof("client")?.finalize().into_bytes())}))?;
        Ok(())
    }

    fn call(&mut self, method: &str, params: Value) -> TestResult<Value> {
        self.sequence += 1;
        let id = self.sequence;
        let socket = self.stream.get_mut();
        serde_json::to_writer(&mut *socket, &json!({"id": id, "method": method, "params": params}))?;
        socket.write_all(b"\n")?;
        socket.flush()?;

        let mut line = Vec::new();
        (&mut self.stream).take(MAX_REPLY).read_until(b'\n', &mut line)?;
        ensure(line.ends_with(b"\n"), format!("{method}: missing or oversized reply"))?;
        let reply: Value = serde_json::from_slice(&line)?;
        ensure(reply["id"] == id, format!("{method}: unexpected reply id"))?;
        reply_result(&reply).map_err(|error| format!("{method}: {error}").into())
    }
}
