use serde_json::{Value, json};
use std::error::Error;
use std::path::PathBuf;
use std::process::Command;
use std::{env, fs, str};

type TestResult<T> = Result<T, Box<dyn Error>>;

fn runner_path(name: &str) -> TestResult<PathBuf> {
    env::var_os(name).map(PathBuf::from).ok_or_else(|| format!("missing runner variable {name}").into())
}

fn run_commands(command: &mut Command, steps: &[(&str, Value)]) -> TestResult<Vec<Value>> {
    for (name, params) in steps {
        command.args(["--cmd", name, "--params", &params.to_string()]);
    }
    let output = command.output()?;
    if !output.status.success() {
        return Err(format!("PhotoCraft CLI failed ({}): {}", output.status, String::from_utf8_lossy(&output.stderr).trim()).into());
    }
    let replies: Vec<Value> = str::from_utf8(&output.stdout)?.lines().map(serde_json::from_str).collect::<Result<_, _>>()?;
    if replies.len() != steps.len() || replies.iter().zip(steps).any(|(reply, (name, _))| reply["command"].as_str() != Some(name)) {
        return Err("PhotoCraft CLI did not return all requested commands in order".into());
    }
    replies
        .into_iter()
        .map(|mut reply| reply.as_object_mut().and_then(|object| object.remove("result")).ok_or_else(|| "PhotoCraft CLI reply lacked a result".into()))
        .collect()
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
    let rows = [("low", 17), ("high", 46)];
    let mut paint = vec![("layer.new.layer", json!({"name": "Pressure samples"}))];
    for (label, y) in rows {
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
    const SCAN_RADIUS: i32 = 11;
    let sample_rows = rows.into_iter().flat_map(|(_, y)| y - SCAN_RADIUS..=y + SCAN_RADIUS);
    let samples: Vec<_> = sample_rows.map(|y| ("document.pixel", json!({"x": 42, "y": y}))).collect();
    let mut pixels = run_commands(Command::new(&cli).arg("run").arg(&painted), &samples)?.into_iter();
    let samples_per_stroke = (2 * SCAN_RADIUS + 1) as usize;
    let mut widths = [0, 0];
    for width in &mut widths {
        for pixel in pixels.by_ref().take(samples_per_stroke) {
            let [_, _, _, alpha] = serde_json::from_value::<[f64; 4]>(pixel)?;
            if alpha > 0.5 {
                *width += 1;
            }
        }
    }
    let [low, high] = widths;
    let evidence_report = json!({"pressure": fixture, "painted_width_px": {"low": low, "high": high}});
    fs::write(evidence.join("pressure.json"), serde_json::to_vec_pretty(&evidence_report)?)?;

    if low == 0 || low >= high {
        return Err(format!("Expected a visible low-pressure stroke narrower than high pressure; measured {low} px and {high} px").into());
    }
    Ok(())
}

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
