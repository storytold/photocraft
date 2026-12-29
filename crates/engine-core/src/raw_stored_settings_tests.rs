//! Camera Raw develop settings stored inside a DNG's own XMP metadata (#28611).

use photocraft_algo::camera_raw::CameraRaw;
use photocraft_io::camera_raw_xmp::{CRS_NS, Crop};
use photocraft_raw::testgen::{DngSpec, Val, mosaic, scene};
use serde_json::json;

use crate::prefs::RawColorSpace;
use crate::{Session, file_cmds};

const W: usize = 48;
const H: usize = 32;
const TAG_XMP: u16 = 700;

fn dng_with_xmp(xmp: Option<&str>) -> Vec<u8> {
    let mut spec = DngSpec::cfa(W, H, mosaic(&scene(W, H), W, [0, 1, 1, 2], 0, 65535));
    if let Some(xmp) = xmp {
        spec.ifd0_extra.push((TAG_XMP, Val::Byte(xmp.as_bytes().to_vec())));
    }
    spec.build()
}

fn xmp_with_crs(attrs: &str) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="{CRS_NS}" {attrs}/></rdf:RDF></x:xmpmeta>"#
    )
}

fn mean_red(session: &Session) -> f32 {
    let state = session.active().expect("active document");
    let surface = state.doc.layer(state.active_layer.expect("active layer")).expect("layer").surface().expect("surface");
    let (w, h) = (state.doc.size.width as i32, state.doc.size.height as i32);
    let mut sum = 0.0f32;
    let mut count = 0u32;
    for y in (h / 4)..(3 * h / 4) {
        for x in (w / 4)..(3 * w / 4) {
            sum += surface.rgba(x, y)[0];
            count += 1;
        }
    }
    sum / count.max(1) as f32
}

fn batch_session(ignore_sidecars: bool) -> Session {
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"askOnMismatch": false, "askOnMissing": false})).unwrap();
    let mut defaults = s.prefs().raw_defaults.clone();
    defaults.color_space = RawColorSpace::ProPhoto;
    defaults.ignore_xmp_sidecars = ignore_sidecars;
    s.batch_raw_open = Some(defaults);
    s
}

/// A DNG with stored exposure and crop opens with both applied, both in ordinary noninteractive
/// opens and in Batch opens.
#[test]
fn dng_with_stored_settings_opens_with_them_without_the_window() {
    let plain = dng_with_xmp(None);
    let mut stored = CameraRaw::default();
    stored.exposure = 1.0;
    let crop = Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let xmp = photocraft_io::camera_raw_xmp::save_with_crop(&stored, Some(crop));
    let with_settings = dng_with_xmp(Some(&xmp));

    // Ordinary noninteractive open (file.open / open_bytes_as).
    let mut s_plain = crate::session();
    file_cmds::open_bytes_as(&mut s_plain, "plain.dng", &plain, None, None).unwrap();
    let mut s_stored = crate::session();
    file_cmds::open_bytes_as(&mut s_stored, "stored.dng", &with_settings, None, None).unwrap();
    assert_eq!((s_plain.active().unwrap().doc.size.width, s_plain.active().unwrap().doc.size.height), (W as u32, H as u32));
    assert_eq!((s_stored.active().unwrap().doc.size.width, s_stored.active().unwrap().doc.size.height), ((W / 2) as u32, (H / 2) as u32));
    assert!(mean_red(&s_stored) > mean_red(&s_plain), "stored +1.00 EV brightens the developed DNG");

    // Batch noninteractive open (raw_open::prepare).
    let mut b_plain = batch_session(false);
    file_cmds::open_bytes_as(&mut b_plain, "plain.dng", &plain, None, None).unwrap();
    let mut b_stored = batch_session(false);
    file_cmds::open_bytes_as(&mut b_stored, "stored.dng", &with_settings, None, None).unwrap();
    assert_eq!((b_stored.active().unwrap().doc.size.width, b_stored.active().unwrap().doc.size.height), ((W / 2) as u32, (H / 2) as u32));
    assert!(mean_red(&b_stored) > mean_red(&b_plain), "Batch open applies stored DNG exposure");
}

/// Settings PhotoCraft does not support inside a DNG are named, as with an `.xmp` settings file.
#[test]
fn unsupported_dng_stored_settings_are_named() {
    let xmp = xmp_with_crs(r#"crs:Exposure2012="+1.00" crs:VignetteAmount="-20" crs:HasSettings="True""#);
    let dng = dng_with_xmp(Some(&xmp));

    // The shared reader used by both the engine and the GUI sidecar/window/Save Images paths
    // reports the unsupported key while keeping the supported exposure.
    let (settings, report) = photocraft_io::raw::dng_stored_settings(&dng).expect("stored settings");
    assert_eq!(settings.exposure, 1.0);
    assert_eq!(report.ignored, vec!["VignetteAmount".to_string()]);

    // Ordinary noninteractive open applies the supported settings and names the unsupported ones in warnings.
    let mut s = crate::session();
    let reply = file_cmds::open_bytes_as(&mut s, "lens.dng", &dng, None, None).unwrap();
    let warnings: Vec<&str> = reply["warnings"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(warnings.iter().any(|w| w.contains("VignetteAmount")), "expected VignetteAmount in warnings: {warnings:?}");

    // Batch open refuses unsupported prior RAW settings and names them, matching `.xmp` sidecars.
    let mut batch = batch_session(false);
    let err = file_cmds::open_bytes_as(&mut batch, "lens.dng", &dng, None, None).unwrap_err();
    assert!(err.to_string().contains("VignetteAmount"), "expected VignetteAmount in Batch error: {err}");
}

/// Precedence rule (not measured in the reference application; keeps today's sidecar behaviour):
/// when an adjacent `.xmp` sidecar is present beside a DNG, the `.xmp` sidecar wins over settings
/// stored inside the DNG.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn adjacent_xmp_sidecar_wins_over_dng_stored_settings() {
    let plain = dng_with_xmp(None);
    let mut dng_settings = CameraRaw::default();
    dng_settings.exposure = 1.0;
    let dng_crop = Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let dng_xmp = photocraft_io::camera_raw_xmp::save_with_crop(&dng_settings, Some(dng_crop));
    let dng = dng_with_xmp(Some(&dng_xmp));

    let mut sidecar_settings = CameraRaw::default();
    sidecar_settings.exposure = -1.0;
    let sidecar_xmp = photocraft_io::camera_raw_xmp::save(&sidecar_settings);

    let dir = std::env::temp_dir().join(format!("photocraft-dng-precedence-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dng_path = dir.join("both.dng");
    let xmp_path = dir.join("both.xmp");
    std::fs::write(&dng_path, &dng).unwrap();
    std::fs::write(&xmp_path, &sidecar_xmp).unwrap();

    let mut b_plain = batch_session(false);
    file_cmds::open_bytes_as(&mut b_plain, "plain.dng", &plain, None, None).unwrap();

    let mut b_both = batch_session(false);
    let dng_path_str = dng_path.to_string_lossy().into_owned();
    file_cmds::open_bytes_as(&mut b_both, "both.dng", &dng, None, Some(dng_path_str)).unwrap();

    let _ = std::fs::remove_file(&xmp_path);
    let _ = std::fs::remove_file(&dng_path);
    let _ = std::fs::remove_dir(&dir);

    // Sidecar has no crop and -1.00 EV; DNG has crop and +1.00 EV. Sidecar must win.
    assert_eq!((b_both.active().unwrap().doc.size.width, b_both.active().unwrap().doc.size.height), (W as u32, H as u32));
    assert!(mean_red(&b_both) < mean_red(&b_plain), "adjacent .xmp sidecar (-1 EV) overrides DNG stored settings (+1 EV)");
}

/// With Ignore XMP Sidecars on, settings stored inside a DNG are ignored too, just like adjacent
/// `.xmp` sidecars.
#[test]
fn ignore_xmp_sidecars_ignores_dng_stored_settings() {
    let plain = dng_with_xmp(None);
    let mut stored = CameraRaw::default();
    stored.exposure = 1.0;
    let crop = Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let xmp = photocraft_io::camera_raw_xmp::save_with_crop(&stored, Some(crop));
    let with_settings = dng_with_xmp(Some(&xmp));

    // Ordinary noninteractive open with ignoreXmpSidecars = true.
    let mut s_plain = crate::session();
    file_cmds::open_bytes_as(&mut s_plain, "plain.dng", &plain, None, None).unwrap();
    let mut s_ignored = crate::session();
    s_ignored.execute("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
    file_cmds::open_bytes_as(&mut s_ignored, "stored.dng", &with_settings, None, None).unwrap();
    assert_eq!((s_ignored.active().unwrap().doc.size.width, s_ignored.active().unwrap().doc.size.height), (W as u32, H as u32));
    assert!((mean_red(&s_ignored) - mean_red(&s_plain)).abs() < 1e-5, "ignoreXmpSidecars skips DNG stored exposure");

    // Batch open with ignore_xmp_sidecars = true.
    let mut b_plain = batch_session(true);
    file_cmds::open_bytes_as(&mut b_plain, "plain.dng", &plain, None, None).unwrap();
    let mut b_ignored = batch_session(true);
    file_cmds::open_bytes_as(&mut b_ignored, "stored.dng", &with_settings, None, None).unwrap();
    assert_eq!((b_ignored.active().unwrap().doc.size.width, b_ignored.active().unwrap().doc.size.height), (W as u32, H as u32));
    assert!((mean_red(&b_ignored) - mean_red(&b_plain)).abs() < 1e-5, "Batch ignore_xmp_sidecars skips DNG stored exposure");
}

/// A DNG without develop settings (no XMP, descriptive-only XMP, or bookkeeping-only `crs:` tags)
/// opens identically to today and still receives any configured RAW opening preset.
#[test]
fn dng_without_develop_settings_opens_as_today() {
    let plain = dng_with_xmp(None);
    let descriptive_xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" dc:creator="Camera"/></rdf:RDF></x:xmpmeta>"#;
    let descriptive = dng_with_xmp(Some(descriptive_xmp));
    let bookkeeping_xmp = xmp_with_crs(r#"crs:Version="15.4" crs:ProcessVersion="15.4" crs:HasSettings="False""#);
    let bookkeeping = dng_with_xmp(Some(&bookkeeping_xmp));

    for bytes in [&plain, &descriptive, &bookkeeping] {
        assert!(photocraft_io::raw::dng_stored_settings(bytes).is_none());
    }

    let mut s_plain = crate::session();
    file_cmds::open_bytes_as(&mut s_plain, "plain.dng", &plain, None, None).unwrap();
    let base_red = mean_red(&s_plain);

    for (name, bytes) in [("descriptive.dng", &descriptive), ("bookkeeping.dng", &bookkeeping)] {
        let mut s = crate::session();
        file_cmds::open_bytes_as(&mut s, name, bytes, None, None).unwrap();
        assert_eq!((s.active().unwrap().doc.size.width, s.active().unwrap().doc.size.height), (W as u32, H as u32));
        assert!((mean_red(&s) - base_red).abs() < 1e-5, "{name} opens identically to plain DNG");

        // Opening preset still applies when the DNG carries no stored develop settings.
        s.execute(
            "prefs.set",
            json!({"values": {
                "rawDefaults.openingDefault": "preset:Bright",
                "rawDefaults.developPresets": [{"name": "Bright", "settings": {"exposure": 0.75}}]
            }}),
        )
        .unwrap();
        file_cmds::open_bytes_as(&mut s, name, bytes, None, None).unwrap();
        assert!(mean_red(&s) > base_red, "{name} still applies the opening preset");
    }
}
