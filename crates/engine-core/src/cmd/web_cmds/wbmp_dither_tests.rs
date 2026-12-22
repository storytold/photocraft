//! #26490: WBMP honours the Noise dither and the Dither amount, in the optimizer the dialog's panes use and in the
//! scripted export.

use super::*;

const W: usize = 64;
const H: usize = 48;

/// A horizontal gray ramp, black on the left to white on the right.
fn ramp() -> Vec<[f32; 4]> {
    (0..W * H)
        .map(|i| {
            let v = (i % W) as f32 / (W - 1) as f32;
            [v, v, v, 1.0]
        })
        .collect()
}

/// The 1-bit pixels (white or not) of the WBMP the optimizer makes of the ramp with `dither` at `amount` percent.
fn wbmp(dither: &str, amount: u32) -> Vec<bool> {
    let st = WebSettings::from_params(&json!({"format": "wbmp", "dither": dither, "ditherAmount": amount}), "x").unwrap();
    let o = optimize(&ramp(), W, Rect::new(0, 0, W as i32, H as i32), &st, None, None, None, 72.0, true).unwrap();
    o.preview.chunks(4).map(|px| px[0] > 127).collect()
}

fn differing(a: &[bool], b: &[bool]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

#[test]
fn noise_differs_from_diffusion() {
    let noise = wbmp("noise", 100);
    let diffusion = wbmp("diffusion", 100);
    assert!(differing(&noise, &diffusion) > 0, "Noise writes other pixels than Diffusion");
    assert!(differing(&noise, &wbmp("none", 100)) > 0, "Noise dithers");
}

#[test]
fn the_dither_amount_scales_diffusion_and_noise() {
    let plain = wbmp("none", 88);
    for dither in ["diffusion", "noise"] {
        assert_eq!(wbmp(dither, 0), plain, "{dither} at 0% is No Dither");
        let (low, high) = (differing(&wbmp(dither, 25), &plain), differing(&wbmp(dither, 100), &plain));
        assert!(low > 0, "{dither} at 25% dithers some pixels");
        assert!(high > low, "{dither}: 100% turns more pixels from No Dither ({high}) than 25% ({low})");
    }
}

#[test]
fn the_scripted_export_writes_what_the_optimizer_makes() {
    let dir = std::env::temp_dir().join(format!("photocraft-web-{}-wbmp-dither", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"color": "#6a6a6a"})).unwrap();
    let mut written = Vec::new();
    for (dither, amount) in [("noise", 88), ("noise", 30), ("diffusion", 60)] {
        let path = dir.join(format!("{dither}-{amount}.wbmp"));
        let params = json!({"format": "wbmp", "dither": dither, "ditherAmount": amount, "path": path.to_string_lossy()});
        s.execute("file.export.saveForWebLegacy", params.clone()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let st = WebSettings::from_params(&params, "x").unwrap();
        let (wd, _, _) = web_document(&doc, &params, &st).unwrap();
        let buf = photocraft_compose::flatten(&wd);
        let o = optimize(&buf.px, wd.size.width as usize, wd.bounds(), &st, None, None, None, 72.0, false).unwrap();
        assert_eq!(bytes, o.bytes, "{dither} {amount}%: the export writes the optimizer's file");
        written.push(bytes);
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_ne!(written[0], written[1], "the scripted Dither amount reaches the WBMP");
}
