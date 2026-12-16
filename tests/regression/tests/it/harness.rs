use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::TestResult;

pub(crate) struct Case {
    bundle: PathBuf,
    fixture: PathBuf,
    work: TempDir,
    evidence: PathBuf,
}

impl Case {
    fn from_runner() -> TestResult<Self> {
        Ok(Self {
            bundle: runner_path("CRAFT_REGRESSION_BUNDLE")?.canonicalize()?,
            fixture: runner_path("CRAFT_REGRESSION_FIXTURE")?,
            work: tempfile::Builder::new().prefix("photocraft-release-").tempdir()?,
            evidence: runner_path("CRAFT_REGRESSION_EVIDENCE")?,
        })
    }

    pub(crate) fn work(&self) -> &Path {
        self.work.path()
    }

    pub(crate) fn evidence(&self) -> &Path {
        &self.evidence
    }

    pub(crate) fn fixture<T: DeserializeOwned>(&self) -> TestResult<T> {
        Ok(serde_json::from_slice(&fs::read(&self.fixture)?)?)
    }

    pub(crate) fn executable(&self, name: &str) -> TestResult<PathBuf> {
        let path = Path::new(name);
        ensure(path.file_name() == Some(OsStr::new(name)), "invalid bundle executable name")?;
        let executable = self.bundle_file(self.bundle.join("Contents/MacOS").join(path))?;
        Ok(executable)
    }

    pub(crate) fn desktop_executable(&self) -> TestResult<PathBuf> {
        let info = fs::read(self.bundle_file(self.bundle.join("Contents/Info.plist"))?)?;
        let plist = if info.starts_with(b"bplist00") {
            craft_plist::parse_binary_with_limits(&info, craft_plist::Limits::default())?
        } else {
            craft_plist::parse_xml_with_limits(&info, craft_plist::Limits::default())?
        };
        let Some(craft_plist::Value::String(name)) = plist.get("CFBundleExecutable") else {
            return Err("missing CFBundleExecutable in packaged app".into());
        };
        self.executable(name)
    }

    fn bundle_file(&self, path: PathBuf) -> TestResult<PathBuf> {
        let file = path.canonicalize()?;
        ensure(file.starts_with(&self.bundle) && file.is_file(), format!("{} must be a file inside the staged bundle", path.display()))?;
        Ok(file)
    }

    pub(crate) fn prepare_documents(&self, extra_config: &str) -> TestResult<PathBuf> {
        let documents = self.work().join("documents");
        let settings = self.work().join("settings");
        fs::create_dir(&documents)?;
        fs::create_dir(&settings)?;
        // Suppress the update prompt and keep the user's settings out of the test.
        fs::write(settings.join("config.toml"), format!("[general]\nautomaticallyCheckUpdates = false\n{extra_config}"))?;
        Ok(documents)
    }

    pub(crate) fn app_env(&self) -> [(&'static str, PathBuf); 3] {
        [
            ("PHOTOCRAFT_CONFIG_DIR", self.work().join("settings")),
            ("CRAFT_MCP_DIR", self.work().join("mcp")),
            ("CRAFT_FLAGS_FILE", self.work().join("flags.json")),
        ]
    }

    pub(crate) fn save_json(&self, name: &str, value: &Value) -> TestResult<()> {
        write_json(&self.evidence.join(name), value)
    }
}

#[derive(Default)]
pub(crate) struct Report {
    checks: BTreeMap<&'static str, Value>,
    pub(crate) environment: Option<Value>,
    pub(crate) measurements: Option<Value>,
}

impl Report {
    pub(crate) fn check<T>(&mut self, name: &'static str, exercise: impl FnOnce() -> TestResult<T>) -> TestResult<T> {
        let result = exercise();
        self.record(name, &result);
        result
    }

    pub(crate) fn record<T>(&mut self, name: &'static str, result: &TestResult<T>) {
        self.checks.insert(name, outcome(result));
    }
}

pub(crate) fn run(exercise: impl FnOnce(&Case, &mut Report) -> TestResult<()>) -> TestResult<()> {
    let output = runner_path("CRAFT_REGRESSION_RESULT")?;
    let mut report = Report::default();
    let result = Case::from_runner().and_then(|case| exercise(&case, &mut report));
    let mut verdict = outcome(&result);
    verdict["version"] = json!(1);
    verdict["checks"] = json!(report.checks);
    if let Some(environment) = report.environment {
        verdict["environment"] = environment;
    }
    if let Some(measurements) = report.measurements {
        verdict["measurements"] = measurements;
    }
    write_json(&output, &verdict)?;
    result
}

pub(crate) fn ensure(condition: bool, message: impl Display) -> TestResult<()> {
    if !condition {
        return Err(message.to_string().into());
    }
    Ok(())
}

fn outcome<T>(result: &TestResult<T>) -> Value {
    match result {
        Ok(_) => json!({"status": "passed"}),
        Err(error) => json!({"status": "failed", "message": error.to_string()}),
    }
}

fn write_json(path: &Path, value: &Value) -> TestResult<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn runner_path(name: &str) -> TestResult<PathBuf> {
    env::var_os(name).map(PathBuf::from).ok_or_else(|| format!("Missing runner variable {name}").into())
}

pub(crate) struct ChildProcess(pub(crate) Child);

impl ChildProcess {
    pub(crate) fn wait(&mut self, timeout: Duration) -> TestResult<ExitStatus> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            thread::sleep(Duration::from_millis(50));
        }
        Err("PhotoCraft did not exit before the process deadline".into())
    }
}

impl Drop for ChildProcess {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
