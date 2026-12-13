use serde_json::{Value, json};
use std::error::Error;
use std::path::PathBuf;
use std::process::Command;
use std::{env, fs, str};

const STROKE_ROWS: [(&str, i32); 2] = [("low", 17), ("high", 46)];
const SCAN_COLUMN: i32 = 42;
const SCAN_RADIUS: i32 = 11;
const SCAN_LENGTH: usize = (2 * SCAN_RADIUS + 1) as usize;

type TestResult<T> = Result<T, Box<dyn Error>>;

#[test]
fn high_pressure_paints_a_wider_stroke_after_reopen() -> TestResult<()> {
    let result = measure_pressure_strokes();
    let verdict = match &result {
        Ok(()) => json!({"version": 1, "status": "passed"}),
        Err(error) => json!({"version": 1, "status": "failed", "message": error.to_string()}),
    };
    fs::write(runner_path("CRAFT_REGRESSION_RESULT")?, serde_json::to_vec(&verdict)?)?;
    result
}

fn measure_pressure_strokes() -> TestResult<()> {
    let bundle = runner_path("CRAFT_REGRESSION_BUNDLE")?.canonicalize()?;
    let cli = bundle.join("Contents/MacOS/photocraft-cli").canonicalize()?;
    if !cli.starts_with(&bundle) || !cli.is_file() {
        return Err("PhotoCraft CLI must be a file inside the staged app bundle".into());
    }
    let evidence = runner_path("CRAFT_REGRESSION_EVIDENCE")?;
    let fixture: Value = serde_json::from_slice(&fs::read(runner_path("CRAFT_REGRESSION_FIXTURE")?)?)?;
    let document = json!({"width": 84, "height": 64, "background": "transparent"});
    let painted = evidence.join("pressure.pcraft");
    let mut paint = vec![("layer.new.layer", json!({"name": "Pressure samples"}))];
    for (label, y) in STROKE_ROWS {
        let pressure = fixture[label].as_f64().filter(|value| (0.0..=1.0).contains(value)).ok_or_else(|| format!("invalid {label} pressure sample"))?;
        let points: Vec<_> = (12..73).step_by(4).map(|x| json!([x, y, pressure])).collect();
        paint.push((
            "paint.stroke",
            json!({
                "points": points,
                "size": 18,
                "hardness": 1,
                "brush": {"pressureSize": true, "pressureOpacity": false, "spacing": 0.25},
                "color": "#18d050",
                "seed": 8
            }),
        ));
    }
    run_commands(Command::new(&cli).args(["run", "--new", &document.to_string()]).arg("--out").arg(&painted), &paint)?;

    // Reload the saved document once and sample perpendicular to both strokes.
    let sample_rows = STROKE_ROWS.into_iter().flat_map(|(_, y)| y - SCAN_RADIUS..=y + SCAN_RADIUS);
    let samples: Vec<_> = sample_rows.map(|y| ("document.pixel", json!({"x": SCAN_COLUMN, "y": y}))).collect();
    let pixels = run_commands(Command::new(&cli).arg("run").arg(&painted), &samples)?;
    let painted_pixels =
        pixels.into_iter().map(|pixel| serde_json::from_value::<[f64; 4]>(pixel).map(|[_, _, _, alpha]| alpha > 0.5)).collect::<Result<Vec<_>, _>>()?;
    // run_commands verifies that each requested pixel has a reply in the same order.
    let (low_pixels, high_pixels) = painted_pixels.split_at(SCAN_LENGTH);
    let low = stroke_width("low", low_pixels)?;
    let high = stroke_width("high", high_pixels)?;
    let evidence_report = json!({"pressure": fixture, "painted_width_px": {"low": low, "high": high}});
    fs::write(evidence.join("pressure.json"), serde_json::to_vec_pretty(&evidence_report)?)?;

    if low >= high {
        return Err(format!("Expected a visible low-pressure stroke narrower than high pressure; measured {low} px and {high} px").into());
    }
    Ok(())
}

fn stroke_width(label: &str, painted: &[bool]) -> TestResult<usize> {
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
    env::var_os(name).map(PathBuf::from).ok_or_else(|| format!("missing runner variable {name}").into())
}

fn run_commands(command: &mut Command, steps: &[(&str, Value)]) -> TestResult<Vec<Value>> {
    for (name, params) in steps {
        command.args(["--cmd", name, "--params", &params.to_string()]);
    }
    let output = command.output().map_err(|error| format!("Could not start PhotoCraft CLI: {error}"))?;
    if !output.status.success() {
        return Err(format!("PhotoCraft CLI failed ({}): {}", output.status, String::from_utf8_lossy(&output.stderr).trim()).into());
    }
    let replies: Vec<Value> = str::from_utf8(&output.stdout)?.lines().map(serde_json::from_str).collect::<Result<_, _>>()?;
    if replies.len() != steps.len() {
        return Err(format!("PhotoCraft CLI returned {} replies for {} commands", replies.len(), steps.len()).into());
    }
    replies
        .into_iter()
        .zip(steps)
        .map(|(mut reply, (name, _))| {
            if reply["command"].as_str() != Some(name) {
                return Err(format!("Expected a reply to {name}, received {}", reply["command"]).into());
            }
            reply.as_object_mut().and_then(|object| object.remove("result")).ok_or_else(|| format!("PhotoCraft CLI reply to {name} lacked a result").into())
        })
        .collect()
}
