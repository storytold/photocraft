use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Instant;

use serde_json::{Value, json};

use crate::TestResult;

pub(crate) struct Session {
    child: Child,
    replies: BufReader<ChildStdout>,
    request_id: u32,
}

impl Session {
    pub(crate) fn start(cli: &Path, workspace: &Path) -> TestResult<Self> {
        let mut child = Command::new(cli)
            .env_remove("PHOTOCRAFT_CONTROL_PORT")
            .args(["serve", "--no-gpu", "--automation-read-root"])
            .arg(workspace)
            .arg("--automation-write-root")
            .arg(workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Could not start PhotoCraft CLI: {error}"))?;
        let replies = BufReader::new(child.stdout.take().ok_or("PhotoCraft CLI stdout unavailable")?);
        Ok(Self { child, replies, request_id: 0 })
    }

    pub(crate) fn call(&mut self, method: &str, params: Value) -> TestResult<Value> {
        self.request(method, params).map(|(result, _)| result)
    }

    pub(crate) fn execute(&mut self, command: &str, params: Value) -> TestResult<(Value, f64)> {
        self.request("engine.execute", json!({"command": command, "params": params})).map_err(|error| format!("{command}: {error}").into())
    }

    pub(crate) fn finish(mut self) -> TestResult<()> {
        drop(self.child.stdin.take());
        let status = self.child.wait()?;
        if !status.success() {
            return Err(format!("PhotoCraft CLI exited with {status}").into());
        }
        Ok(())
    }

    fn request(&mut self, method: &str, params: Value) -> TestResult<(Value, f64)> {
        self.request_id += 1;
        let mut request = serde_json::to_vec(&json!({"id": self.request_id, "method": method, "params": params}))?;
        request.push(b'\n');
        let stdin = self.child.stdin.as_mut().ok_or("PhotoCraft CLI stdin unavailable")?;
        let mut line = String::new();

        let start = Instant::now();
        stdin.write_all(&request)?;
        let read = self.replies.read_line(&mut line)?;
        let elapsed_ms = start.elapsed().as_secs_f64() * 1_000.0;

        if read == 0 {
            return Err(format!("PhotoCraft CLI closed stdout while handling {method}").into());
        }
        let mut reply: Value = serde_json::from_str(&line)?;
        if reply["id"].as_u64() != Some(u64::from(self.request_id)) || reply["ok"].as_bool() != Some(true) {
            return Err(format!("PhotoCraft CLI rejected {method}: {reply}").into());
        }
        let result =
            reply.as_object_mut().and_then(|object| object.remove("result")).ok_or_else(|| format!("PhotoCraft CLI reply to {method} lacked a result"))?;
        Ok((result, elapsed_ms))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
