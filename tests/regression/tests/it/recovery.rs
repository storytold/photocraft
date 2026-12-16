use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::TestResult;
use crate::desktop::Desktop;
use crate::document::{Marker, expect_marker};
use crate::harness::{Case, Report, ensure, run};

// Five minutes is the shortest autosave interval exposed by File Handling.
const AUTOSAVE_MINUTES: u64 = 5;

#[test]
fn autosave_crash_recovery() -> TestResult<()> {
    run(exercise)
}

fn exercise(case: &Case, report: &mut Report) -> TestResult<()> {
    let marker = Marker::load(case)?;
    let config = format!("\n[fileHandling]\nautosave = true\nautosaveMinutes = {AUTOSAVE_MINUTES}\nrecoverOnLaunch = true\n");
    let documents = case.prepare_documents(&config)?;
    let recovery = case.work().join("settings/Recovery");
    let name = "recovery-marker.png";
    let source = documents.join(name);
    marker.write(&source)?;
    let original_hash = Sha256::digest(fs::read(&source)?);
    let points = marker.centers();

    report.check("unsaved-edit-autosaved-before-forced-stop", || {
        let mut desktop = Desktop::start(case, &documents, "desktop.log")?;
        let minutes = desktop.engine("prefs.get", json!({"path": "fileHandling.autosaveMinutes"}))?;
        ensure(minutes == AUTOSAVE_MINUTES, "PhotoCraft did not load the test autosave interval")?;
        desktop.open(name)?;
        let [marked, empty] = marker.capture(case, &mut desktop, name, points, "opened.json")?;
        expect_marker(marked, empty)?;
        desktop.engine("layer.translate", json!({"dx": marker.horizontal_offset, "dy": 0}))?;
        let [old, new] = marker.capture(case, &mut desktop, name, points, "edited.json")?;
        expect_marker(new, old)?;

        let (entry, bundle, sidecar) = wait_for_snapshot(&recovery, name)?;
        case.save_json(
            "snapshot.json",
            &json!({
                "document_name": entry["document_name"],
                "revision": entry["revision"],
                "permissions": {
                    "directory": permissions(&recovery)?,
                    "bundle": permissions(&bundle)?,
                    "sidecar": permissions(&sidecar)?
                }
            }),
        )?;
        ensure(Sha256::digest(fs::read(&source)?) == original_hash, "autosave modified the original PNG")?;
        desktop.force_stop()
    })?;

    report.check("fresh-process-recovers-unsaved-pixels", || {
        // No file arguments. Only recovery in the same isolated profile can open this document.
        let mut desktop = Desktop::start(case, &documents, "recovery.log")?;
        let [old, new] = marker.capture(case, &mut desktop, name, points, "recovered.json")?;
        expect_marker(new, old)?;
        ensure(Sha256::digest(fs::read(&source)?) == original_hash, "recovery modified the original PNG")?;
        desktop.finish()
    })
}

fn wait_for_snapshot(recovery: &Path, name: &str) -> TestResult<(Value, PathBuf, PathBuf)> {
    let deadline = Instant::now() + Duration::from_secs(AUTOSAVE_MINUTES * 60 + 40);
    while Instant::now() < deadline {
        match fs::read_dir(recovery) {
            Ok(entries) => {
                for entry in entries {
                    let sidecar = entry?.path();
                    if sidecar.extension().is_none_or(|extension| extension != "json") {
                        continue;
                    }
                    let data: Value = serde_json::from_slice(&fs::read(&sidecar)?)?;
                    let bundle = sidecar.with_extension("pcraft");
                    if data["document_name"] == name && bundle.join("manifest.json").is_file() {
                        return Ok((data, bundle, sidecar));
                    }
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        thread::sleep(Duration::from_millis(500));
    }
    Err("PhotoCraft did not publish an autosave for the unsaved document".into())
}

#[cfg(unix)]
fn permissions(path: &Path) -> TestResult<String> {
    use std::os::unix::fs::PermissionsExt;
    Ok(format!("{:#o}", path.metadata()?.permissions().mode() & 0o7777))
}

#[cfg(not(unix))]
fn permissions(path: &Path) -> TestResult<String> {
    Ok(if path.metadata()?.permissions().readonly() { "read-only" } else { "writable" }.into())
}
