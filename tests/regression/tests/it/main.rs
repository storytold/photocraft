mod session;

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::{env, fs};

use serde_json::{Value, json};

use crate::session::Session;

const CANVAS_WIDTH: i32 = 640;
const CANVAS_HEIGHT: i32 = 128;
const STROKE_ROWS: [(&str, i32); 2] = [("low", 32), ("high", 94)];
const SCAN_RADIUS: i32 = 11;
const WARMUP_PAIRS: usize = 2;
const MEASURED_PAIRS: usize = 20;

type TestResult<T> = Result<T, Box<dyn Error>>;

#[derive(Default)]
struct Evidence {
    checks: BTreeMap<&'static str, Value>,
    stroke_ms: Vec<f64>,
}

#[test]
fn brush_pressure_changes_width_and_survives_reopening() -> TestResult<()> {
    let mut evidence = Evidence::default();
    let result = exercise_brush_pressure(&mut evidence);
    let mut verdict = match &result {
        Ok(()) => json!({"version": 1, "status": "passed"}),
        Err(error) => json!({"version": 1, "status": "failed", "message": error.to_string()}),
    };
    verdict["checks"] = json!(evidence.checks);
    if !evidence.stroke_ms.is_empty() {
        verdict["environment"] = json!({
            "renderer": "cpu",
            "entry_point": "headless-stdio",
            "timing_scope": "stroke-request-write-to-reply-read"
        });
        verdict["measurements"] = json!({"paint-stroke-round-trip": {"unit": "ms", "samples": evidence.stroke_ms}});
    }
    fs::write(runner_path("CRAFT_REGRESSION_RESULT")?, serde_json::to_vec(&verdict)?)?;
    result
}

fn exercise_brush_pressure(evidence: &mut Evidence) -> TestResult<()> {
    let bundle = runner_path("CRAFT_REGRESSION_BUNDLE")?.canonicalize()?;
    let cli = bundle.join("Contents/MacOS/photocraft-cli").canonicalize()?;
    if !cli.starts_with(&bundle) || !cli.is_file() {
        return Err("PhotoCraft CLI must be a file inside the staged app bundle".into());
    }
    let workspace = runner_path("CRAFT_REGRESSION_EVIDENCE")?;
    let fixture: Value = serde_json::from_slice(&fs::read(runner_path("CRAFT_REGRESSION_FIXTURE")?)?)?;
    let strokes = [stroke_params(&fixture, STROKE_ROWS[0])?, stroke_params(&fixture, STROKE_ROWS[1])?];
    let mut session = Session::start(&cli, &workspace)?;
    for pair in 0..WARMUP_PAIRS + MEASURED_PAIRS {
        if pair > 0 {
            session.call("doc.close", json!({}))?;
        }
        session.call("doc.new", json!({"width": CANVAS_WIDTH, "height": CANVAS_HEIGHT, "background": "transparent"}))?;
        session.execute("layer.new.layer", json!({"name": "Pressure samples"}))?;
        for stroke in &strokes {
            let (_, elapsed_ms) = session.execute("paint.stroke", stroke.clone())?;
            if pair >= WARMUP_PAIRS {
                evidence.stroke_ms.push(elapsed_ms);
            }
        }
    }

    let before = match measure_widths(&mut session) {
        Ok(widths) => widths,
        Err(error) => {
            let result = Err(error);
            evidence.record("pressure-changes-width", &result);
            return result;
        }
    };
    let [low, high] = before;
    let pressure = if low < high {
        Ok(())
    } else {
        Err(format!("Expected a visible low-pressure stroke narrower than high pressure; measured {low} px and {high} px").into())
    };
    evidence.record("pressure-changes-width", &pressure);

    let persistence = check_saved_document(&mut session, &workspace, &fixture, before);
    evidence.record("width-survives-reopen", &persistence);
    let shutdown = session.finish();
    pressure.and(persistence).and(shutdown)
}

impl Evidence {
    fn record(&mut self, name: &'static str, result: &TestResult<()>) {
        let check = match result {
            Ok(()) => json!({"status": "passed"}),
            Err(error) => json!({"status": "failed", "message": error.to_string()}),
        };
        self.checks.insert(name, check);
    }
}

fn stroke_params(fixture: &Value, (label, y): (&str, i32)) -> TestResult<Value> {
    let pressure = fixture[label].as_f64().filter(|value| (0.0..=1.0).contains(value)).ok_or_else(|| format!("Invalid {label} pressure sample"))?;
    let points: Vec<_> = (24..CANVAS_WIDTH - 24).step_by(6).map(|x| json!([x, y, pressure])).collect();
    Ok(json!({
        "points": points,
        "size": 18,
        "hardness": 1,
        "brush": {"pressureSize": true, "pressureOpacity": false, "spacing": 0.25},
        "color": "#18d050",
        "seed": 8
    }))
}

fn check_saved_document(session: &mut Session, workspace: &Path, fixture: &Value, before: [usize; 2]) -> TestResult<()> {
    let path = workspace.join("pressure.pcraft");
    session.call("doc.save", json!({"path": path}))?;
    session.call("doc.close", json!({}))?;
    session.call("doc.open", json!({"path": path}))?;
    let after = measure_widths(session)?;
    let report = json!({
        "pressure": fixture,
        "before_save_width_px": {"low": before[0], "high": before[1]},
        "painted_width_px": {"low": after[0], "high": after[1]}
    });
    fs::write(workspace.join("pressure.json"), serde_json::to_vec_pretty(&report)?)?;
    if before != after {
        return Err(format!("Stroke widths changed after reopening the saved document: {before:?} became {after:?}").into());
    }
    Ok(())
}

fn measure_widths(session: &mut Session) -> TestResult<[usize; 2]> {
    let [low, high] = STROKE_ROWS;
    Ok([stroke_width(session, low)?, stroke_width(session, high)?])
}

fn stroke_width(session: &mut Session, (label, y): (&str, i32)) -> TestResult<usize> {
    let mut painted = Vec::new();
    for sample_y in y - SCAN_RADIUS..=y + SCAN_RADIUS {
        let (pixel, _) = session.execute("document.pixel", json!({"x": CANVAS_WIDTH / 2, "y": sample_y}))?;
        let [_, _, _, alpha] = serde_json::from_value::<[f64; 4]>(pixel)?;
        painted.push(alpha > 0.5);
    }
    let center = painted.len() / 2;
    if !painted[center] || painted[0] || painted[painted.len() - 1] {
        return Err(format!("The {label}-pressure stroke must cover its center with clear pixels on both sides").into());
    }
    let width = painted[..center].iter().rev().take_while(|&&pixel| pixel).count() + painted[center..].iter().take_while(|&&pixel| pixel).count();
    if painted.iter().filter(|&&pixel| pixel).count() != width {
        return Err(format!("The {label}-pressure stroke has disconnected pixels in its cross-section").into());
    }
    Ok(width)
}

fn runner_path(name: &str) -> TestResult<PathBuf> {
    env::var_os(name).map(PathBuf::from).ok_or_else(|| format!("Missing runner variable {name}").into())
}
