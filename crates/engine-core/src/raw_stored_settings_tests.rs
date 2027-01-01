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

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let dng_path = dir.join("both.dng");
    let xmp_path = dir.join("both.xmp");
    std::fs::write(&dng_path, &dng).unwrap();
    std::fs::write(&xmp_path, &sidecar_xmp).unwrap();

    let mut b_plain = batch_session(false);
    file_cmds::open_bytes_as(&mut b_plain, "plain.dng", &plain, None, None).unwrap();

    let mut b_both = batch_session(false);
    let dng_path_str = dng_path.to_string_lossy().into_owned();
    file_cmds::open_bytes_as(&mut b_both, "both.dng", &dng, None, Some(dng_path_str)).unwrap();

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

/// Image Processor's temporary first-RAW preview opens on the default-developed image with
/// `DEVELOPED_NOTE` preserved and without pre-applying either sensor-stage or RGB-only DNG
/// stored settings, so RAW Develop can resolve them once.
#[test]
fn deferred_raw_opening_keeps_default_develop_for_sensor_and_rgb_dng_settings() {
    let plain = dng_with_xmp(None);
    let mut sensor_stored = CameraRaw::default();
    sensor_stored.exposure = 1.0;
    let crop = Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let sensor_dng = dng_with_xmp(Some(&photocraft_io::camera_raw_xmp::save_with_crop(&sensor_stored, Some(crop))));

    let mut rgb_stored = CameraRaw::default();
    rgb_stored.contrast = 50.0;
    rgb_stored.saturation = 40.0;
    let rgb_dng = dng_with_xmp(Some(&photocraft_io::camera_raw_xmp::save(&rgb_stored)));

    let mut s_plain = crate::session();
    file_cmds::open_bytes_as(&mut s_plain, "plain.dng", &plain, None, None).unwrap();
    let plain_red = mean_red(&s_plain);

    for (name, bytes) in [("sensor.dng", &sensor_dng), ("rgb.dng", &rgb_dng)] {
        let mut s = crate::session();
        let reply = s.with_deferred_raw_opening(|s| file_cmds::open_bytes_as(s, name, bytes, None, None)).unwrap();
        let warnings: Vec<&str> = reply["warnings"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert!(warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE)), "{name} must keep DEVELOPED_NOTE when deferred: {warnings:?}");
        let doc = &s.active().unwrap().doc;
        assert_eq!((doc.size.width, doc.size.height), (W as u32, H as u32), "{name} must not pre-crop");
        assert!((mean_red(&s) - plain_red).abs() < 1e-5, "{name} must stay on default-developed pixels when deferred");
    }
}

/// Real `file.automate.batch` (default options and profile-only suppression) and
/// `file.scripts.imageProcessor` (default folder path) apply embedded DNG settings, while
/// explicit Image Processor first-image `rawSettings` remain authoritative.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn batch_and_image_processor_folder_paths_apply_dng_stored_settings() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};

    let temp = tempfile::tempdir().unwrap();
    let src_plain = temp.path().join("src-plain");
    let src_stored = temp.path().join("src-stored");
    std::fs::create_dir_all(&src_plain).unwrap();
    std::fs::create_dir_all(&src_stored).unwrap();

    let plain = dng_with_xmp(None);
    let mut stored = CameraRaw::default();
    stored.exposure = 1.0;
    let crop = Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let with_settings = dng_with_xmp(Some(&photocraft_io::camera_raw_xmp::save_with_crop(&stored, Some(crop))));

    let plain_path = src_plain.join("photo.dng");
    let stored_path = src_stored.join("photo.dng");
    std::fs::write(&plain_path, &plain).unwrap();
    std::fs::write(&stored_path, &with_settings).unwrap();

    let open_output = |path: &std::path::Path| {
        let bytes = std::fs::read(path).unwrap();
        let mut s = crate::session();
        file_cmds::open_bytes_as(&mut s, path.file_name().unwrap().to_str().unwrap(), &bytes, None, None).unwrap();
        let doc = &s.active().unwrap().doc;
        ((doc.size.width, doc.size.height), mean_red(&s))
    };

    // 1. Batch with default options (both suppressOpenOptions and suppressWarnings false).
    let out_batch_plain = temp.path().join("batch-default-plain");
    let out_batch_stored = temp.path().join("batch-default-stored");
    let mut s = crate::session();
    s.execute("file.automate.batch", json!({"input": src_plain.to_string_lossy(), "output": out_batch_plain.to_string_lossy(), "format": "png", "steps": []}))
        .unwrap();
    s.execute(
        "file.automate.batch",
        json!({"input": src_stored.to_string_lossy(), "output": out_batch_stored.to_string_lossy(), "format": "png", "steps": []}),
    )
    .unwrap();
    let (plain_size, plain_red) = open_output(&out_batch_plain.join("photo.png"));
    let (stored_size, stored_red) = open_output(&out_batch_stored.join("photo.png"));
    assert_eq!(plain_size, (W as u32, H as u32));
    assert_eq!(stored_size, ((W / 2) as u32, (H / 2) as u32), "Batch default path applies stored DNG crop");
    assert!(stored_red > plain_red, "Batch default path applies stored DNG exposure");

    // 2. Batch with profile-only suppression (suppressWarnings: true, suppressOpenOptions: false).
    let out_batch_quiet = temp.path().join("batch-quiet-stored");
    s.execute(
        "file.automate.batch",
        json!({"input": src_stored.to_string_lossy(), "output": out_batch_quiet.to_string_lossy(), "format": "png", "suppressWarnings": true, "steps": []}),
    )
    .unwrap();
    let (quiet_size, quiet_red) = open_output(&out_batch_quiet.join("photo.png"));
    assert_eq!(quiet_size, ((W / 2) as u32, (H / 2) as u32), "Batch profile-only suppression applies stored DNG crop");
    assert!(quiet_red > plain_red, "Batch profile-only suppression applies stored DNG exposure");

    // 3. Image Processor default folder path (no explicit first-image settings).
    let out_ip_stored = temp.path().join("ip-default-stored");
    let ip_res = s
        .execute("file.scripts.imageProcessor", json!({"input": src_stored.to_string_lossy(), "output": out_ip_stored.to_string_lossy(), "format": "png"}))
        .unwrap();
    let ip_file = ip_res["files"][0].as_str().expect("Image Processor output file");
    let (ip_size, ip_red) = open_output(std::path::Path::new(ip_file));
    assert_eq!(ip_size, ((W / 2) as u32, (H / 2) as u32), "Image Processor default folder path applies stored DNG crop");
    assert!(ip_red > plain_red, "Image Processor default folder path applies stored DNG exposure");

    // 4. Image Processor with explicit first-image settings keeps explicit settings authoritative.
    let out_ip_explicit = temp.path().join("ip-explicit-stored");
    let mut explicit_cr = CameraRaw::default();
    explicit_cr.exposure = -1.0;
    let defaults = s.prefs().raw_defaults.clone();
    let ip_exp = s
        .execute(
            "file.scripts.imageProcessor",
            json!({
                "input": src_stored.to_string_lossy(),
                "output": out_ip_explicit.to_string_lossy(),
                "format": "png",
                "openFirstImage": true,
                "rawSettings": {
                    "firstPath": stored_path.to_string_lossy(),
                    "settings": explicit_cr,
                    "defaults": defaults,
                    "crop": null
                }
            }),
        )
        .unwrap();
    let ip_exp_file = ip_exp["files"][0].as_str().expect("Image Processor explicit output file");
    let (exp_size, exp_red) = open_output(std::path::Path::new(ip_exp_file));
    assert_eq!(exp_size, (W as u32, H as u32), "explicit rawSettings with no crop overrides embedded DNG crop");
    assert!(exp_red < plain_red, "explicit rawSettings (-1 EV) overrides embedded DNG exposure (+1 EV)");

    // 5. A notice from the folder input leaves later action Opens on the ordinary opening policy:
    //    a subsequent recorded file.openAs behaves identically with and without an unsupported key
    //    on the initial input (neither reading an adjacent sidecar nor leaking notices).
    let action_input = temp.path().join("action-input.dng");
    let primary = dng_with_xmp(Some(&xmp_with_crs(r#"crs:VignetteAmount="-20" crs:HasSettings="True""#)));
    std::fs::write(&action_input, &primary).unwrap();
    let second_dng = temp.path().join("second-unsupported.dng");
    let second_xmp = xmp_with_crs(
        r#"crs:Exposure2012="+1.00" crs:VignetteAmount="-20" crs:HasSettings="True" crs:HasCrop="True" crs:CropTop="0.25" crs:CropLeft="0.25" crs:CropBottom="0.75" crs:CropRight="0.75""#,
    );
    std::fs::write(&second_dng, dng_with_xmp(Some(&second_xmp))).unwrap();
    std::fs::write(second_dng.with_extension("xmp"), b"invalid XMP").unwrap();
    let mut s = crate::session();
    s.actions_mut().list.push(Action::new("Open RAW", vec![ActionStep::new("file.openAs", json!({"path": second_dng}))])).unwrap();
    for (command, label) in [("file.automate.batch", "batch"), ("file.scripts.imageProcessor", "processor")] {
        for (ignore, size) in [(false, stored_size), (true, plain_size)] {
            s.prefs.edit(|prefs| prefs.raw_defaults.ignore_xmp_sidecars = ignore);
            let mut run = |input: &std::path::Path, tag: &str| {
                s.execute(
                    command,
                    json!({
                        "input": [input], "output": temp.path().join(format!("out-{label}-{tag}-{ignore}")), "format": "png", "action": "Open RAW",
                    }),
                )
                .unwrap()
            };
            let with_notice = run(&action_input, "notice");
            let without_notice = run(&plain_path, "plain");
            assert_eq!(with_notice["errors"], json!([]), "{label} with notice: {with_notice}");
            assert_eq!(without_notice["errors"], json!([]), "{label} without notice: {without_notice}");
            let with_file = with_notice["files"][0].as_str().expect("folder action output file (with notice)");
            let without_file = without_notice["files"][0].as_str().expect("folder action output file (without notice)");
            let with_out = open_output(std::path::Path::new(with_file));
            let without_out = open_output(std::path::Path::new(without_file));
            assert_eq!(with_out.0, size, "{label}: ignoreXmpSidecars={ignore}");
            assert_eq!(with_out.0, without_out.0, "{label}: output size must match with and without initial notice");
            assert!((with_out.1 - without_out.1).abs() < 1e-5, "{label}: output pixels must match with and without initial notice");
            assert!(without_notice.get("notices").is_none(), "{label}: plain input must not emit notices for recorded Open: {without_notice}");
            if ignore {
                assert!(with_notice.get("notices").is_none(), "{label}: ignoreXmpSidecars skips initial notice: {with_notice}");
            } else {
                let notices = with_notice["notices"].as_array().expect("initial input notice");
                assert_eq!(notices.len(), 1, "{label}: recorded Open must not append notices only because initial input had one: {notices:?}");
                assert_eq!(notices[0]["file"], json!(action_input), "{label}: notice must belong only to initial input: {notices:?}");
            }
        }
    }
}

/// Default Batch (both suppress flags off, or `suppressWarnings` only) and default Image Processor
/// folder runs honor sidecar precedence in trusted sessions: a conflicting adjacent `.xmp` sidecar
/// wins over embedded DNG settings, `ignoreXmpSidecars` skips both, and gated sessions do not read
/// ambient sidecars.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn default_batch_and_image_processor_honor_adjacent_xmp_sidecar_precedence() {
    let temp = tempfile::tempdir().unwrap();
    let src_plain = temp.path().join("src-plain");
    let src_conflict = temp.path().join("src-conflict");
    std::fs::create_dir_all(&src_plain).unwrap();
    std::fs::create_dir_all(&src_conflict).unwrap();

    let plain = dng_with_xmp(None);
    let mut embedded = CameraRaw::default();
    embedded.exposure = 1.0;
    let crop = Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let with_settings = dng_with_xmp(Some(&photocraft_io::camera_raw_xmp::save_with_crop(&embedded, Some(crop))));

    let mut sidecar_cr = CameraRaw::default();
    sidecar_cr.exposure = -1.0;
    let sidecar_xmp = photocraft_io::camera_raw_xmp::save(&sidecar_cr);

    std::fs::write(src_plain.join("photo.dng"), &plain).unwrap();
    std::fs::write(src_conflict.join("photo.dng"), &with_settings).unwrap();
    std::fs::write(src_conflict.join("photo.xmp"), &sidecar_xmp).unwrap();

    let open_output = |path: &std::path::Path| {
        let bytes = std::fs::read(path).unwrap();
        let mut s = crate::session();
        file_cmds::open_bytes_as(&mut s, path.file_name().unwrap().to_str().unwrap(), &bytes, None, None).unwrap();
        let doc = &s.active().unwrap().doc;
        ((doc.size.width, doc.size.height), mean_red(&s))
    };

    let mut s = crate::session();
    let out_plain = temp.path().join("out-plain");
    s.execute("file.automate.batch", json!({"input": src_plain.to_string_lossy(), "output": out_plain.to_string_lossy(), "format": "png", "steps": []}))
        .unwrap();
    let (_, plain_red) = open_output(&out_plain.join("photo.png"));

    // 1. Batch default (both suppress flags off): sidecar (-1 EV, no crop) beats embedded (+1 EV, crop).
    let out_batch_default = temp.path().join("out-batch-default");
    s.execute(
        "file.automate.batch",
        json!({"input": src_conflict.to_string_lossy(), "output": out_batch_default.to_string_lossy(), "format": "png", "steps": []}),
    )
    .unwrap();
    let (bd_size, bd_red) = open_output(&out_batch_default.join("photo.png"));
    assert_eq!(bd_size, (W as u32, H as u32), "Batch default keeps full size from adjacent .xmp sidecar");
    assert!(bd_red < plain_red, "Batch default applies -1 EV from adjacent .xmp sidecar");

    // 2. Batch with suppressWarnings only: sidecar wins over embedded DNG settings.
    let out_batch_quiet = temp.path().join("out-batch-quiet");
    s.execute(
        "file.automate.batch",
        json!({"input": src_conflict.to_string_lossy(), "output": out_batch_quiet.to_string_lossy(), "format": "png", "suppressWarnings": true, "steps": []}),
    )
    .unwrap();
    let (bq_size, bq_red) = open_output(&out_batch_quiet.join("photo.png"));
    assert_eq!(bq_size, (W as u32, H as u32), "Batch suppressWarnings-only keeps full size from adjacent .xmp sidecar");
    assert!(bq_red < plain_red, "Batch suppressWarnings-only applies -1 EV from adjacent .xmp sidecar");

    // 3. Image Processor default folder path: sidecar wins over embedded DNG settings.
    let out_ip = temp.path().join("out-ip");
    let ip_res = s
        .execute("file.scripts.imageProcessor", json!({"input": src_conflict.to_string_lossy(), "output": out_ip.to_string_lossy(), "format": "png"}))
        .unwrap();
    let ip_file = ip_res["files"][0].as_str().expect("Image Processor output file");
    let (ip_size, ip_red) = open_output(std::path::Path::new(ip_file));
    assert_eq!(ip_size, (W as u32, H as u32), "Image Processor default keeps full size from adjacent .xmp sidecar");
    assert!(ip_red < plain_red, "Image Processor default applies -1 EV from adjacent .xmp sidecar");

    // 4. With ignoreXmpSidecars = true, neither sidecar nor embedded DNG settings apply.
    let out_ignored = temp.path().join("out-ignored");
    s.execute("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
    s.execute("file.automate.batch", json!({"input": src_conflict.to_string_lossy(), "output": out_ignored.to_string_lossy(), "format": "png", "steps": []}))
        .unwrap();
    let (ig_size, ig_red) = open_output(&out_ignored.join("photo.png"));
    assert_eq!(ig_size, (W as u32, H as u32), "ignoreXmpSidecars keeps full size");
    assert!((ig_red - plain_red).abs() < 1e-3, "ignoreXmpSidecars skips both sidecar and embedded DNG exposure");

    // 5. In a gated session, ambient sidecars are not read (only the opened DNG's own embedded settings apply).
    fn allow(_: &str, _: &serde_json::Value) -> crate::Result<()> {
        Ok(())
    }
    s.execute("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": false})).unwrap();
    s.authorize = Some(allow);
    let out_gated = temp.path().join("out-gated");
    s.execute("file.automate.batch", json!({"input": src_conflict.to_string_lossy(), "output": out_gated.to_string_lossy(), "format": "png", "steps": []}))
        .unwrap();
    let (gated_size, gated_red) = open_output(&out_gated.join("photo.png"));
    assert_eq!(gated_size, ((W / 2) as u32, (H / 2) as u32), "gated session does not read ambient sidecar and uses embedded DNG crop");
    assert!(gated_red > plain_red, "gated session does not read ambient sidecar and uses embedded DNG exposure");
}

/// Default Batch on a DNG without embedded settings does not read an adjacent `.xmp` sidecar
/// (neither applying a valid +1 EV sidecar nor failing on a malformed one), preserving today's
/// default Batch behaviour for RAW files without stored DNG settings.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn default_batch_ignores_sidecars_for_dng_without_embedded_settings() {
    let temp = tempfile::tempdir().unwrap();
    let src_plain = temp.path().join("src-plain");
    let src_plus_ev = temp.path().join("src-plus-ev");
    let src_malformed = temp.path().join("src-malformed");
    std::fs::create_dir_all(&src_plain).unwrap();
    std::fs::create_dir_all(&src_plus_ev).unwrap();
    std::fs::create_dir_all(&src_malformed).unwrap();

    let plain = dng_with_xmp(None);
    let mut sidecar_cr = CameraRaw::default();
    sidecar_cr.exposure = 1.0;
    let sidecar_xmp = photocraft_io::camera_raw_xmp::save(&sidecar_cr);

    std::fs::write(src_plain.join("photo.dng"), &plain).unwrap();
    std::fs::write(src_plus_ev.join("photo.dng"), &plain).unwrap();
    std::fs::write(src_plus_ev.join("photo.xmp"), &sidecar_xmp).unwrap();
    std::fs::write(src_malformed.join("photo.dng"), &plain).unwrap();
    std::fs::write(src_malformed.join("photo.xmp"), b"not valid xmp").unwrap();

    let out_plain = temp.path().join("out-plain");
    let out_plus_ev = temp.path().join("out-plus-ev");
    let out_malformed = temp.path().join("out-malformed");

    let mut s = crate::session();
    let res_plain = s
        .execute("file.automate.batch", json!({"input": src_plain.to_string_lossy(), "output": out_plain.to_string_lossy(), "format": "png", "steps": []}))
        .unwrap();
    assert_eq!(res_plain["errors"], json!([]), "plain Batch run should succeed: {res_plain}");

    let res_plus_ev = s
        .execute("file.automate.batch", json!({"input": src_plus_ev.to_string_lossy(), "output": out_plus_ev.to_string_lossy(), "format": "png", "steps": []}))
        .unwrap();
    assert_eq!(res_plus_ev["errors"], json!([]), "Batch beside +1 EV sidecar should succeed: {res_plus_ev}");

    let res_malformed = s
        .execute(
            "file.automate.batch",
            json!({"input": src_malformed.to_string_lossy(), "output": out_malformed.to_string_lossy(), "format": "png", "steps": []}),
        )
        .unwrap();
    assert_eq!(res_malformed["errors"], json!([]), "Batch beside malformed sidecar should succeed: {res_malformed}");

    let plain_png = std::fs::read(out_plain.join("photo.png")).unwrap();
    let plus_ev_png = std::fs::read(out_plus_ev.join("photo.png")).unwrap();
    let malformed_png = std::fs::read(out_malformed.join("photo.png")).unwrap();
    assert_eq!(plus_ev_png, plain_png, "default Batch must not apply adjacent +1 EV sidecar to a DNG without embedded settings");
    assert_eq!(malformed_png, plain_png, "default Batch must match plain output beside a malformed sidecar on a DNG without embedded settings");
}

/// Unsupported stored DNG keys (e.g. `VignetteAmount`):
/// - Batch with `suppressOpenOptions` keeps its existing prior-settings refusal (per-file error
///   naming the unsupported key, no exported file).
/// - Default Batch, `suppressWarnings`-only Batch, recorded `overrideOpen` Batch, and Image
///   Processor without explicit `rawSettings` apply supported settings, export the file, and
///   report the unsupported key in `notices`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn batch_rejects_unsupported_stored_dng_settings_across_open_modes() {
    let temp = tempfile::tempdir().unwrap();
    let src = temp.path().join("src");
    let src_plain = temp.path().join("src-plain");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&src_plain).unwrap();

    let plain = dng_with_xmp(None);
    let xmp = xmp_with_crs(r#"crs:Exposure2012="+1.00" crs:VignetteAmount="-20" crs:HasSettings="True""#);
    let dng = dng_with_xmp(Some(&xmp));
    std::fs::write(src_plain.join("lens.dng"), &plain).unwrap();
    std::fs::write(src.join("lens.dng"), &dng).unwrap();

    let open_mean_red = |path: &std::path::Path| {
        let bytes = std::fs::read(path).unwrap();
        let mut s = crate::session();
        file_cmds::open_bytes_as(&mut s, path.file_name().unwrap().to_str().unwrap(), &bytes, None, None).unwrap();
        mean_red(&s)
    };

    let out_plain = temp.path().join("out-plain");
    let mut s = crate::session();
    s.execute("file.automate.batch", json!({"input": src_plain.to_string_lossy(), "output": out_plain.to_string_lossy(), "format": "png", "steps": []}))
        .unwrap();
    let plain_red = open_mean_red(&out_plain.join("lens.png"));

    let notice_cases: [(&str, serde_json::Value); 3] = [
        ("default", json!({"steps": []})),
        ("suppress-warnings", json!({"suppressWarnings": true, "steps": []})),
        ("override-open", json!({"overrideOpen": true, "steps": [["file.openAs", {"path": "recorded.dng"}]]})),
    ];

    for (label, extra) in notice_cases {
        let out = temp.path().join(format!("out-{label}"));
        let mut params = json!({
            "input": src.to_string_lossy(),
            "output": out.to_string_lossy(),
            "format": "png",
        });
        if let (Some(dst), Some(src_obj)) = (params.as_object_mut(), extra.as_object()) {
            for (k, v) in src_obj {
                dst.insert(k.clone(), v.clone());
            }
        }
        let mut s = crate::session();
        let res = s.execute("file.automate.batch", params).unwrap();
        assert_eq!(res["errors"], json!([]), "{label}: expected no per-file errors, got {res}");
        let exported = out.join("lens.png");
        assert!(exported.exists(), "{label}: expected exported file even with unsupported stored key");
        assert!(open_mean_red(&exported) > plain_red, "{label}: expected supported +1 EV adjustment to apply");
        let notices = res["notices"].as_array().unwrap_or_else(|| panic!("{label}: expected notices array in {res}"));
        let setting_notices: Vec<_> = notices.iter().filter(|notice| notice["unsupportedRawSettings"].is_string()).collect();
        assert_eq!(setting_notices.len(), 1, "{label}: expected one unsupported-settings notice, got {notices:?}");
        assert!(setting_notices[0]["unsupportedRawSettings"].as_str().unwrap().contains("VignetteAmount"), "{label}: {notices:?}");
        assert_eq!(setting_notices[0]["file"], json!(src.join("lens.dng")), "{label}: the notice names the input");
    }

    // suppressOpenOptions goes through prepare_with_settings -> dng_prior_settings and still refuses.
    let out_suppress_open = temp.path().join("out-suppress-open-options");
    let mut s = crate::session();
    let res = s
        .execute(
            "file.automate.batch",
            json!({
                "input": src.to_string_lossy(),
                "output": out_suppress_open.to_string_lossy(),
                "format": "png",
                "suppressOpenOptions": true,
                "steps": [],
            }),
        )
        .unwrap();
    let errors = res["errors"].as_array().expect("errors array");
    assert_eq!(errors.len(), 1, "suppress-open-options: expected one per-file error, got {res}");
    assert!(errors[0].to_string().contains("VignetteAmount"), "suppress-open-options: expected VignetteAmount in per-file error: {errors:?}");
    assert!(!out_suppress_open.join("lens.png").exists(), "suppress-open-options: unsupported stored settings must fail before exporting");

    // Image Processor without explicit rawSettings exports with supported settings and reports a notice.
    let out_ip = temp.path().join("out-image-processor");
    let mut s = crate::session();
    let ip_res = s
        .execute(
            "file.scripts.imageProcessor",
            json!({
                "input": src.to_string_lossy(),
                "output": out_ip.to_string_lossy(),
                "format": "png",
            }),
        )
        .unwrap();
    assert_eq!(ip_res["errors"], json!([]), "image-processor: expected no errors, got {ip_res}");
    let ip_file = ip_res["files"][0].as_str().expect("image-processor exported file");
    assert!(std::path::Path::new(ip_file).exists(), "image-processor: expected exported file at {ip_file}");
    assert!(open_mean_red(std::path::Path::new(ip_file)) > plain_red, "image-processor: expected supported +1 EV adjustment to apply");
    let ip_notices = ip_res["notices"].as_array().unwrap_or_else(|| panic!("image-processor: expected notices array in {ip_res}"));
    assert!(
        ip_notices.iter().any(|notice| notice.to_string().contains("VignetteAmount")),
        "image-processor: expected notice naming VignetteAmount, got {ip_notices:?}"
    );
}

/// Recorded Batch opens (`overrideOpen: true` with both suppress flags off and a recorded
/// `file.openAs` step) honor the caller's `ignoreXmpSidecars` preference and trusted adjacent
/// `.xmp` sidecar precedence over embedded DNG settings, while never reading ambient sidecars
/// in gated sessions or for DNGs without embedded settings.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn batch_override_open_honors_ignore_xmp_sidecars_and_sidecar_precedence() {
    let temp = tempfile::tempdir().unwrap();
    let src_plain = temp.path().join("src-plain");
    let src_embedded = temp.path().join("src-embedded");
    let src_conflict = temp.path().join("src-conflict");
    let src_plain_with_sidecar = temp.path().join("src-plain-sidecar");
    for dir in [&src_plain, &src_embedded, &src_conflict, &src_plain_with_sidecar] {
        std::fs::create_dir_all(dir).unwrap();
    }

    let plain = dng_with_xmp(None);
    let mut embedded = CameraRaw::default();
    embedded.exposure = 1.0;
    let crop = Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let with_settings = dng_with_xmp(Some(&photocraft_io::camera_raw_xmp::save_with_crop(&embedded, Some(crop))));

    let mut sidecar_cr = CameraRaw::default();
    sidecar_cr.exposure = -1.0;
    let sidecar_xmp = photocraft_io::camera_raw_xmp::save(&sidecar_cr);

    std::fs::write(src_plain.join("photo.dng"), &plain).unwrap();
    std::fs::write(src_embedded.join("photo.dng"), &with_settings).unwrap();
    std::fs::write(src_conflict.join("photo.dng"), &with_settings).unwrap();
    std::fs::write(src_conflict.join("photo.xmp"), &sidecar_xmp).unwrap();
    std::fs::write(src_plain_with_sidecar.join("photo.dng"), &plain).unwrap();
    std::fs::write(src_plain_with_sidecar.join("photo.xmp"), &sidecar_xmp).unwrap();

    let open_output = |path: &std::path::Path| {
        let bytes = std::fs::read(path).unwrap();
        let mut s = crate::session();
        file_cmds::open_bytes_as(&mut s, path.file_name().unwrap().to_str().unwrap(), &bytes, None, None).unwrap();
        let doc = &s.active().unwrap().doc;
        ((doc.size.width, doc.size.height), mean_red(&s))
    };
    let steps = json!([["file.openAs", {"path": "recorded.dng"}]]);

    let mut s = crate::session();
    let out_plain = temp.path().join("out-plain");
    s.execute(
        "file.automate.batch",
        json!({"input": src_plain.to_string_lossy(), "output": out_plain.to_string_lossy(), "format": "png", "overrideOpen": true, "steps": steps}),
    )
    .unwrap();
    let (_, plain_red) = open_output(&out_plain.join("photo.png"));

    // 1. Caller's ignoreXmpSidecars = true leaves an embedded-crop DNG uncropped and unbrightened.
    let out_ignored = temp.path().join("out-ignored");
    s.execute("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
    s.execute(
        "file.automate.batch",
        json!({"input": src_embedded.to_string_lossy(), "output": out_ignored.to_string_lossy(), "format": "png", "overrideOpen": true, "steps": steps}),
    )
    .unwrap();
    let (ig_size, ig_red) = open_output(&out_ignored.join("photo.png"));
    assert_eq!(ig_size, (W as u32, H as u32), "overrideOpen must honor caller's ignoreXmpSidecars and leave output uncropped");
    assert!((ig_red - plain_red).abs() < 1e-3, "overrideOpen must honor caller's ignoreXmpSidecars and skip embedded exposure");

    // 2. Trusted recorded Batch open lets an adjacent .xmp sidecar override embedded DNG settings.
    let out_trusted = temp.path().join("out-trusted");
    s.execute("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": false})).unwrap();
    s.execute(
        "file.automate.batch",
        json!({"input": src_conflict.to_string_lossy(), "output": out_trusted.to_string_lossy(), "format": "png", "overrideOpen": true, "steps": steps}),
    )
    .unwrap();
    let (tr_size, tr_red) = open_output(&out_trusted.join("photo.png"));
    assert_eq!(tr_size, (W as u32, H as u32), "trusted overrideOpen uses adjacent .xmp sidecar (no crop)");
    assert!(tr_red < plain_red, "trusted overrideOpen applies -1 EV from adjacent .xmp sidecar");

    // 3. Plain DNG without embedded settings does not read an ambient adjacent .xmp sidecar.
    let out_plain_sidecar = temp.path().join("out-plain-sidecar");
    s.execute(
        "file.automate.batch",
        json!({"input": src_plain_with_sidecar.to_string_lossy(), "output": out_plain_sidecar.to_string_lossy(), "format": "png", "overrideOpen": true, "steps": steps}),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(out_plain_sidecar.join("photo.png")).unwrap(),
        std::fs::read(out_plain.join("photo.png")).unwrap(),
        "overrideOpen must not read ambient sidecars for DNGs without embedded settings"
    );

    // 4. Gated session does not read ambient sidecars; embedded DNG settings apply instead.
    fn allow(_: &str, _: &serde_json::Value) -> crate::Result<()> {
        Ok(())
    }
    s.authorize = Some(allow);
    let out_gated = temp.path().join("out-gated");
    s.execute(
        "file.automate.batch",
        json!({"input": src_conflict.to_string_lossy(), "output": out_gated.to_string_lossy(), "format": "png", "overrideOpen": true, "steps": steps}),
    )
    .unwrap();
    let (ga_size, ga_red) = open_output(&out_gated.join("photo.png"));
    assert_eq!(ga_size, ((W / 2) as u32, (H / 2) as u32), "gated overrideOpen must not read ambient sidecar and uses embedded crop");
    assert!(ga_red > plain_red, "gated overrideOpen must not read ambient sidecar and uses embedded +1 EV");
}

/// Default Batch, `suppressWarnings`-only Batch, recorded `overrideOpen` Batch, and default Image
/// Processor folder runs must not fail when a DNG with stored settings sits beside a metadata-only
/// or malformed adjacent `.xmp` sidecar: they fall back to RAW Defaults, export the file, and
/// report the ignored sidecar in `notices` (even when an opening preset re-develops the raw).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn default_batch_and_override_open_tolerate_unloadable_adjacent_xmp_beside_stored_dng() {
    let temp = tempfile::tempdir().unwrap();
    let src_plain = temp.path().join("src-plain");
    let src_metadata = temp.path().join("src-metadata");
    let src_malformed = temp.path().join("src-malformed");
    for dir in [&src_plain, &src_metadata, &src_malformed] {
        std::fs::create_dir_all(dir).unwrap();
    }

    let plain = dng_with_xmp(None);
    let mut embedded = CameraRaw::default();
    embedded.exposure = 1.0;
    let crop = Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let with_settings = dng_with_xmp(Some(&photocraft_io::camera_raw_xmp::save_with_crop(&embedded, Some(crop))));
    let metadata_only_xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" dc:creator="Camera"/></rdf:RDF></x:xmpmeta>"#;

    std::fs::write(src_plain.join("photo.dng"), &plain).unwrap();
    std::fs::write(src_metadata.join("photo.dng"), &with_settings).unwrap();
    std::fs::write(src_metadata.join("photo.xmp"), metadata_only_xmp).unwrap();
    std::fs::write(src_malformed.join("photo.dng"), &with_settings).unwrap();
    std::fs::write(src_malformed.join("photo.xmp"), b"not valid xmp").unwrap();

    let open_output = |path: &std::path::Path| {
        let bytes = std::fs::read(path).unwrap();
        let mut s = crate::session();
        file_cmds::open_bytes_as(&mut s, path.file_name().unwrap().to_str().unwrap(), &bytes, None, None).unwrap();
        let doc = &s.active().unwrap().doc;
        ((doc.size.width, doc.size.height), mean_red(&s))
    };

    let out_plain = temp.path().join("out-plain");
    let mut s = crate::session();
    s.execute("file.automate.batch", json!({"input": src_plain.to_string_lossy(), "output": out_plain.to_string_lossy(), "format": "png", "steps": []}))
        .unwrap();
    let (_, plain_red) = open_output(&out_plain.join("photo.png"));

    for (kind, src_dir) in [("metadata-only", &src_metadata), ("malformed", &src_malformed)] {
        // 1. Default Batch, suppressWarnings-only Batch, and recorded overrideOpen Batch.
        let batch_cases: [(&str, serde_json::Value); 3] = [
            ("default", json!({"steps": []})),
            ("suppress-warnings", json!({"suppressWarnings": true, "steps": []})),
            ("override-open", json!({"overrideOpen": true, "steps": [["file.openAs", {"path": "recorded.dng"}]]})),
        ];
        for (mode, extra) in batch_cases {
            let out = temp.path().join(format!("out-{kind}-{mode}"));
            let mut params = json!({
                "input": src_dir.to_string_lossy(),
                "output": out.to_string_lossy(),
                "format": "png",
            });
            if let (Some(dst), Some(src_obj)) = (params.as_object_mut(), extra.as_object()) {
                for (k, v) in src_obj {
                    dst.insert(k.clone(), v.clone());
                }
            }
            let mut s = crate::session();
            let res = s.execute("file.automate.batch", params).unwrap();
            assert_eq!(res["errors"], json!([]), "{kind}/{mode}: expected no errors, got {res}");
            let exported = out.join("photo.png");
            assert!(exported.exists(), "{kind}/{mode}: expected exported file");
            let (size, red) = open_output(&exported);
            assert_eq!(size, (W as u32, H as u32), "{kind}/{mode}: rejected sidecar falls back to RAW Defaults (uncropped)");
            assert!((red - plain_red).abs() < 1e-3, "{kind}/{mode}: rejected sidecar falls back to RAW Defaults exposure");
            let notices = res["notices"].as_array().unwrap_or_else(|| panic!("{kind}/{mode}: expected notices in {res}"));
            assert!(
                notices.iter().any(|n| n["unsupportedRawSettings"].as_str().is_some_and(|w| w.contains("photo.xmp"))),
                "{kind}/{mode}: expected notice naming photo.xmp, got {notices:?}"
            );
        }

        // 2. Recorded overrideOpen with an opening preset configured: preset applies and
        //    the ignored-sidecar notice survives develop_settings in both warnings and batch notices.
        let dng_path = src_dir.join("photo.dng");
        let dng_path_str = dng_path.to_string_lossy().into_owned();
        let mut s = crate::session();
        s.execute(
            "prefs.set",
            json!({"values": {
                "rawDefaults.openingDefault": "preset:Dark",
                "rawDefaults.developPresets": [{"name": "Dark", "settings": {"exposure": -0.75}}]
            }}),
        )
        .unwrap();
        s.batch_open = Some(crate::state::BatchOpen { path: dng_path_str.clone(), sources: Vec::new(), raw_ppi: 300.0, read_only: false, notices: Vec::new() });
        let reply = file_cmds::open_bytes_as(&mut s, "photo.dng", &with_settings, None, Some(dng_path_str)).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!((doc.size.width, doc.size.height), (W as u32, H as u32), "{kind}/override-preset: falls back to opening preset (uncropped)");
        assert!(mean_red(&s) < plain_red, "{kind}/override-preset: opening preset (-0.75 EV) applies");
        let warnings: Vec<&str> = reply["warnings"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert!(
            warnings.iter().any(|w| w.contains("photo.xmp")),
            "{kind}/override-preset: ignored-sidecar warning must survive develop_settings: {warnings:?}"
        );
        let batch_notices = &s.batch_open.as_ref().unwrap().notices;
        assert!(
            batch_notices.iter().any(|n| n["unsupportedRawSettings"].as_str().is_some_and(|w| w.contains("photo.xmp"))),
            "{kind}/override-preset: ignored-sidecar notice must be recorded in batch_open notices: {batch_notices:?}"
        );

        // 3. Default Image Processor folder run.
        let out_ip = temp.path().join(format!("out-{kind}-ip"));
        let mut s = crate::session();
        let ip_res =
            s.execute("file.scripts.imageProcessor", json!({"input": src_dir.to_string_lossy(), "output": out_ip.to_string_lossy(), "format": "png"})).unwrap();
        assert_eq!(ip_res["errors"], json!([]), "{kind}/ip: expected no errors, got {ip_res}");
        let ip_file = ip_res["files"][0].as_str().expect("Image Processor exported file");
        let (ip_size, ip_red) = open_output(std::path::Path::new(ip_file));
        assert_eq!(ip_size, (W as u32, H as u32), "{kind}/ip: rejected sidecar falls back to RAW Defaults (uncropped)");
        assert!((ip_red - plain_red).abs() < 1e-3, "{kind}/ip: rejected sidecar falls back to RAW Defaults exposure");
        let ip_notices = ip_res["notices"].as_array().unwrap_or_else(|| panic!("{kind}/ip: expected notices in {ip_res}"));
        assert!(
            ip_notices.iter().any(|n| n["unsupportedRawSettings"].as_str().is_some_and(|w| w.contains("photo.xmp"))),
            "{kind}/ip: expected notice naming photo.xmp, got {ip_notices:?}"
        );
    }
}
