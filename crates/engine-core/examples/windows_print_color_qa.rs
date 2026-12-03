//! Disposable Windows print acceptance fixture. The harness creates a named local file queue.

use serde_json::{Value, json};
use std::{fs::File, path::Path};

fn fixture(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut encoder = png::Encoder::new(File::create(path)?, 600, 600);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    // Two broad original color swatches over an original narrow black/white comb.
    let pixels: Vec<u8> = (0..600)
        .flat_map(|y| {
            (0..600).flat_map(move |x| match (x, y) {
                (50..250, 50..300) => [218, 41, 28],
                (350..550, 50..300) => [28, 74, 220],
                (60..540, 420..540) if (x / 4) % 2 == 0 => [0, 0, 0],
                _ => [255, 255, 255],
            })
        })
        .collect();
    writer.write_image_data(&pixels)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [case, queue, evidence] = args.as_slice() else { return Err("expected a case, queue, and output directory".into()) };
    if !cfg!(windows) || !queue.starts_with("PhotoCraft QA file ") {
        return Err("this test requires the disposable Windows file queue".into());
    }
    let source = Path::new(evidence).join("source.png");
    fixture(&source)?;
    let as_command_path = |path: &Path| path.to_string_lossy().replace('\\', "/");
    let mut s = photocraft_engine_core::session();
    photocraft_engine_core::file_cmds::open_bytes_as(&mut s, "source.png", &std::fs::read(&source)?, None, Some(as_command_path(&source)))?;
    s.execute("image.imageSize", json!({"resolution": 300, "resample": "none"}))?;
    let profile = if case == "p3" { "display-p3" } else { "srgb" };
    s.execute("edit.assignProfile", json!({"profile": profile}))?;
    let page = s.execute("file.print.page", json!({"printer": queue, "orientation": "portrait"}))?;
    let settings = page["printerSettings"].as_str().ok_or("the driver returned no saved settings")?;
    let mode = match case.as_str() {
        "driver-srgb" | "p3" => "printerManages",
        "application-srgb" => "photocraftManages",
        "unmanaged-srgb" => "noColorManagement",
        _ => return Err("unknown acceptance case".into()),
    };
    let native_params = json!({
        "printer": queue, "printerSettings": settings, "paper": page["paper"], "colorHandling": mode,
        "printerProfile": "srgb", "intent": "relative", "bpc": true, "description": false, "labels": false,
    });
    let paper = page["paper"].clone();
    if case == "p3" {
        let error = s.execute("file.print", native_params).expect_err("non-sRGB requires the PDF route with these settings").to_string();
        assert!(error.contains("requires PDF printing"), "{error}");
        let output = Path::new(evidence).join("display-p3-app-export.pdf");
        let pdf = s.execute(
            "file.print",
            json!({
                "paper": paper, "colorHandling": mode, "output": as_command_path(&output), "send": false,
            }),
        )?;
        assert_eq!(pdf["sent"], false);
        let bytes = std::fs::read(output)?;
        assert!(bytes.windows(9).any(|w| w == b"/ICCBased"), "the fallback PDF carries its source ICC profile");
        println!("{}", json!({"case": case, "profile": profile, "savedDriverSettings": true, "nativeRefusal": error, "pdf": pdf}));
    } else {
        let printed = s.execute("file.print", native_params)?;
        assert_eq!(printed["sent"], true);
        assert_eq!(printed["pdf"], Value::Null);
        assert_eq!(printed["command"], Value::Null);
        assert_eq!(printed["spooler"]["printer"], queue.as_str());
        let width = printed["imageRect"][2].as_f64().ok_or("no image width")?;
        assert!((width - 144.0).abs() < 0.1, "600 pixels at 300 ppi");
        println!("{}", json!({"case": case, "profile": profile, "savedDriverSettings": true, "mode": mode, "paper": paper, "result": printed}));
    }
    Ok(())
}
