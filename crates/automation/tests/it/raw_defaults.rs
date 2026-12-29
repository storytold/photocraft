//! #7789: the headless (MCP) `doc.open` opens a developed raw at Preferences › Raw Defaults ›
//! Resolution, as the app's File › Open does.

use photocraft_automation::Headless;
use photocraft_raw::testgen::{DngSpec, mosaic, scene};
use serde_json::json;

#[test]
fn doc_open_gives_a_raw_the_raw_defaults_resolution() {
    let dir = std::env::temp_dir().join(format!("pc-raw-defaults-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (w, h) = (24, 16);
    let path = dir.join("IMG_0001.dng");
    std::fs::write(&path, DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535)).build()).unwrap();
    let mut headless = Headless::trusted_local();
    headless.handle("engine.execute", json!({"command": "prefs.set", "params": {"path": "rawDefaults.resolution", "value": 240}})).unwrap();
    headless.handle("doc.open", json!({"path": path.to_str().unwrap()})).unwrap();
    assert_eq!(headless.session.active().unwrap().doc.resolution_dpi, 240.0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A workspace open can develop the admitted sensor bytes. Its opening defaults come from the
/// session's preset library, and opening a RAW does not implicitly admit a neighbouring XMP.
#[test]
fn doc_open_applies_global_and_camera_presets_in_a_scoped_session() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (w, h) = (48, 32);
    let mut raw = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535));
    raw.make = "PhotoCraft Test".into();
    raw.model = "Studio".into();
    std::fs::write(dir.join("studio.dng"), raw.build()).unwrap();
    raw.model = "Travel".into();
    std::fs::write(dir.join("travel.dng"), raw.build()).unwrap();

    let sidecar = serde_json::from_value(json!({"exposure": -2.0})).unwrap();
    let sidecar_xmp = photocraft_io::camera_raw_xmp::save(&sidecar);
    std::fs::write(dir.join("travel.xmp"), sidecar_xmp).unwrap();

    let open_and_sample = |headless: &mut Headless, path: &str| {
        let opened = headless.handle("doc.open", json!({"path": path})).unwrap();
        assert_ne!(opened["alreadyOpen"], true, "expected a fresh RAW develop for {path}");
        let state = headless.session.active().unwrap();
        let surface = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap();
        let sample = (8..32).map(|x| surface.rgba(x, 16)[0]).sum::<f32>();
        // Reopening an active source otherwise selects the existing document without redeveloping it.
        headless.handle("doc.close", json!({})).unwrap();
        sample
    };
    let set_presets = |headless: &mut Headless| {
        headless
            .handle(
                "engine.execute",
                json!({"command": "prefs.set", "params": {"values": {
                    "rawDefaults.openingDefault": "preset:Bright",
                    "rawDefaults.overrideOpeningByCamera": true,
                    "rawDefaults.cameraOpeningDefaults": [
                        {"camera": {"make": "PhotoCraft Test", "model": "Studio"}, "default": "preset:Dark"}
                    ],
                    "rawDefaults.developPresets": [
                        {"name": "Bright", "settings": {"exposure": 0.75, "contrast": 10.0}},
                        {"name": "Dark", "settings": {"exposure": -0.5}}
                    ]
                }}}),
            )
            .unwrap();
    };
    let workspace = photocraft_automation::AuthorizedWorkspace::new(Some(dir), None).unwrap();
    let mut scoped = Headless::with_workspace(workspace);
    let factory = open_and_sample(&mut scoped, "travel.dng");
    set_presets(&mut scoped);
    let global = open_and_sample(&mut scoped, "travel.dng");
    let camera = open_and_sample(&mut scoped, "studio.dng");
    assert!(
        camera < factory && factory < global,
        "each RAW uses the corresponding preference, independently of the adjacent sidecar: camera={camera}, factory={factory}, global={global}"
    );

    // The local CLI path streams other formats and retains the RAW bytes from the admitted file.
    let mut local = Headless::trusted_local();
    set_presets(&mut local);
    assert_eq!(open_and_sample(&mut local, dir.join("travel.dng").to_str().unwrap()), global);
}

#[test]
fn headless_open_reports_a_missing_preset_even_with_an_empty_library() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("no-preset.dng");
    let (w, h) = (48, 32);
    std::fs::write(&path, DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535)).build()).unwrap();
    let mut headless = Headless::trusted_local();
    headless.session.execute("prefs.set", json!({"path":"rawDefaults.openingDefault","value":"preset:Missing"})).unwrap();
    let opened = headless.handle("doc.open", json!({"path":path.to_str().unwrap()})).unwrap();
    assert!(opened["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|s| s.contains("missing or invalid"))));
}

#[test]
fn doc_open_applies_dng_stored_settings_with_factory_prefs() {
    use photocraft_io::camera_raw_xmp::CRS_NS;
    use photocraft_raw::testgen::Val;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (w, h) = (48, 32);
    let plain = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535)).build();
    let xmp = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="{CRS_NS}" crs:HasSettings="True" crs:Exposure2012="+1.00" crs:HasCrop="True" crs:CropTop="0.25" crs:CropLeft="0.25" crs:CropBottom="0.75" crs:CropRight="0.75" crs:VignetteAmount="-20"/></rdf:RDF></x:xmpmeta>"#
    );
    let mut stored_spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535));
    stored_spec.ifd0_extra.push((700, Val::Byte(xmp.into_bytes())));
    let stored = stored_spec.build();

    std::fs::write(dir.join("plain.dng"), &plain).unwrap();
    std::fs::write(dir.join("stored.dng"), &stored).unwrap();

    let mean_red = |headless: &Headless| {
        let state = headless.session.active().unwrap();
        let surface = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap();
        let (dw, dh) = (state.doc.size.width as i32, state.doc.size.height as i32);
        let mut sum = 0.0f32;
        let mut count = 0u32;
        for y in (dh / 4)..(3 * dh / 4) {
            for x in (dw / 4)..(3 * dw / 4) {
                sum += surface.rgba(x, y)[0];
                count += 1;
            }
        }
        sum / count.max(1) as f32
    };

    // Trusted local headless open with factory preferences (no opening preset configured).
    let mut local = Headless::trusted_local();
    local.handle("doc.open", json!({"path": dir.join("plain.dng").to_str().unwrap()})).unwrap();
    let plain_red = mean_red(&local);
    local.handle("doc.close", json!({})).unwrap();

    let opened = local.handle("doc.open", json!({"path": dir.join("stored.dng").to_str().unwrap()})).unwrap();
    assert_eq!((opened["width"].as_u64(), opened["height"].as_u64()), (Some((w / 2) as u64), Some((h / 2) as u64)));
    assert!(mean_red(&local) > plain_red, "trusted local headless open applies stored DNG exposure");
    assert!(opened["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|s| s.contains("VignetteAmount"))));

    // Scoped workspace headless open with factory preferences.
    let workspace = photocraft_automation::AuthorizedWorkspace::new(Some(dir), None).unwrap();
    let mut scoped = Headless::with_workspace(workspace);
    let opened = scoped.handle("doc.open", json!({"path": "stored.dng"})).unwrap();
    assert_eq!((opened["width"].as_u64(), opened["height"].as_u64()), (Some((w / 2) as u64), Some((h / 2) as u64)));
    assert!(mean_red(&scoped) > plain_red, "workspace headless open applies stored DNG exposure");
    assert!(opened["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|s| s.contains("VignetteAmount"))));
}
