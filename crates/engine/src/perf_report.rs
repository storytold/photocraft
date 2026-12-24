//! The performance report (Help › Performance Report…, `photocraft-cli perf-report`): a fixed set of
//! timed workloads on synthetic documents, with the machine, settings and plug-ins they ran under.
//!
//! The report is a local file. Nothing here sends anything: the user reads it and decides whether
//! to share it. It must therefore never hold what identifies a person or their work: no file,
//! document, preset or layer names, no paths, no user or host name. [`settings`] keeps only
//! numbers, switches and known choices, and [`privacy::scrub`] removes this account's names from
//! every remaining text (a driver's description, say) before a report is handed out.
//!
//! [`run`] covers the engine without a window. The desktop app adds its frame timings
//! (`photocraft_ui_egui::perf_report`).

pub mod machine;
pub mod privacy;
pub mod settings;
pub mod workloads;

use serde_json::{Value, json};

use crate::CoreSession;

/// The report's layout version, raised when a reader has to change.
pub const SCHEMA: u32 = 1;

/// The suggested file name.
pub const FILE_NAME: &str = "photocraft-performance-report.json";

/// p50, p95 and max of `samples` (nearest rank) with the samples themselves, in ms.
pub fn timing(samples: &[f64]) -> Value {
    let mut sorted: Vec<f64> = samples.iter().copied().filter(|v| v.is_finite()).collect();
    sorted.sort_by(f64::total_cmp);
    let rank = |q: f64| {
        let k = ((q * sorted.len() as f64).ceil() as usize).max(1) - 1;
        sorted.get(k).copied().map(round)
    };
    json!({
        "samples": sorted.len(),
        "p50Ms": rank(0.5),
        "p95Ms": rank(0.95),
        "maxMs": sorted.last().copied().map(round),
        "samplesMs": samples.iter().copied().filter(|v| v.is_finite()).map(round).collect::<Vec<_>>(),
    })
}

/// Hundredths of a millisecond: finer digits are noise.
fn round(ms: f64) -> f64 {
    (ms * 100.0).round() / 100.0
}

/// What the report says about the program, the machine and `session` before anything is measured.
pub fn environment(session: &CoreSession) -> Value {
    json!({
        "app": {
            "version": crate::build_info::long_version(),
            "debugBuild": cfg!(debug_assertions),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
        },
        "machine": machine::describe(),
        "scratchDisk": machine::scratch(),
        "changedSettings": settings::changed_preferences(session.prefs()),
        "environmentOverrides": settings::environment_overrides(),
        "plugins": settings::plugins(),
        "openDocuments": settings::documents(session),
    })
}

/// The whole report for `environment` and the finished `sections` (each `(key, value)`), scrubbed.
pub fn assemble(environment: Value, sections: Vec<(&str, Value)>) -> Value {
    let mut report = json!({
        "report": "PhotoCraft performance report",
        "schema": SCHEMA,
        "privacy": "Contains no file, document, layer or preset names, no paths and no user or computer name.",
        "environment": environment,
    });
    for (key, value) in sections {
        report[key] = value;
    }
    privacy::Identity::current().scrub(&mut report);
    report
}

/// The headless report: [`environment`] and the engine workloads.
pub fn run(session: &CoreSession, options: &workloads::Options, watch: &dyn workloads::Watch) -> crate::Result<Value> {
    let environment = environment(session);
    let engine = workloads::run(&session.prefs().performance, options, watch)?;
    Ok(assemble(environment, vec![("engine", engine)]))
}

/// The `n` slowest finished rows of `rows` by median, as `(name, p50 ms)`.
pub fn slowest(rows: &Value, n: usize) -> Vec<(String, f64)> {
    let mut found: Vec<(String, f64)> =
        rows.as_array().into_iter().flatten().filter_map(|row| Some((row.get("name")?.as_str()?.to_owned(), row.pointer("/time/p50Ms")?.as_f64()?))).collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found.truncate(n);
    found
}
