//! RAW Develop's Save Images through `file.rawSaveImages`: each raw developed with its own settings and written under
//! the name the parts give it, a taken name numbered and never replaced, the size, depth and format options applied, and every
//! option PhotoCraft can't honour refused before anything is written.

use std::path::{Path, PathBuf};

use photocraft_raw::testgen::{DngSpec, mosaic, scene};
use serde_json::{Value, json};

use super::{RAW_SAVE_IMAGES, RawSaveInput, encode_jpeg_to_limit, save_raw_images};
use crate::jobs::JobCtx;

const SIZE: (usize, usize) = (48, 32);

/// A small raw file.
fn dng() -> Vec<u8> {
    let (w, h) = SIZE;
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 30000));
    spec.as_shot_neutral = Some([0.5, 1.0, 0.7]);
    spec.build()
}

/// Raws `names` written into `dir`.
fn raws(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
    let bytes = dng();
    names
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::write(&path, &bytes).unwrap();
            path
        })
        .collect()
}

/// Name parts `name_` + a three-digit serial number.
fn numbered() -> Value {
    json!([{"Name": "AsIs"}, {"Text": "_"}, {"Serial": {"digits": 3}}, null])
}

fn save(files: Value, options: Value) -> crate::Result<Value> {
    crate::session().execute(RAW_SAVE_IMAGES, json!({"files": files, "options": options}))
}

/// The mean brightness and the size of the picture in the file at `path`.
fn picture(path: &Path) -> (f32, u32, u32) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let doc = photocraft_io::import(&path.file_name().unwrap().to_string_lossy(), &bytes).unwrap().document;
    let flat = photocraft_compose::flatten(&doc);
    let mean = flat.px.iter().map(|p| p[0] + p[1] + p[2]).sum::<f32>() / flat.px.len().max(1) as f32;
    (mean, doc.size.width, doc.size.height)
}

#[test]
fn each_raw_is_developed_with_its_own_settings_and_named_by_the_parts_with_one_counter() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let [a, b] = raws(dir.path(), &["a.dng", "b.dng"]).try_into().unwrap();
    let before = std::fs::read(&a).unwrap();
    let files = json!([{"path": a, "settings": {"exposure": 0.0}}, {"path": b, "settings": {"exposure": 2.0}}]);
    let options = json!({"destination": "newLocation", "folder": out, "parts": numbered(), "begin": 7, "format": "png"});
    let report = save(files, options).unwrap();
    assert_eq!(report["errors"], json!([]), "{report}");
    let (first, second) = (out.join("a_007.png"), out.join("b_008.png"));
    assert!(first.is_file() && second.is_file(), "one counter across the raws: {report}");
    assert!(report["nextBegin"].as_u64() > Some(8), "the next save starts after the last number used");
    assert!(picture(&second).0 > picture(&first).0, "the raw with more exposure is brighter");
    assert_eq!(std::fs::read(&a).unwrap(), before, "the original is untouched");
}

#[test]
fn path_only_save_uses_embedded_dng_settings_and_reports_unsupported_keys() {
    use photocraft_io::camera_raw_xmp::CRS_NS;
    use photocraft_raw::testgen::Val;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lens.dng");
    let plain = dir.path().join("plain.dng");
    let xmp = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="{CRS_NS}" crs:HasSettings="True" crs:Exposure2012="+1.00" crs:HasCrop="True" crs:CropLeft="0" crs:CropTop="0" crs:CropRight="0.5" crs:CropBottom="0.5" crs:VignetteAmount="-20"/></rdf:RDF></x:xmpmeta>"#
    );
    let (w, h) = SIZE;
    let mut spec = DngSpec::cfa(w, h, vec![12000; w * h]);
    std::fs::write(&plain, spec.build()).unwrap();
    spec.ifd0_extra.push((700, Val::Byte(xmp.into_bytes())));
    std::fs::write(&path, spec.build()).unwrap();

    let mut s = crate::session();
    let mut run = |file: Value, folder: &str, ignore: bool| {
        s.prefs.edit(|prefs| prefs.raw_defaults.ignore_xmp_sidecars = ignore);
        let result = s
            .execute(
                RAW_SAVE_IMAGES,
                json!({
                    "files": [file], "options": {"format": "png", "destination": "newLocation", "folder": dir.path().join(folder)},
                }),
            )
            .unwrap();
        assert_eq!(result["errors"], json!([]), "{result}");
        let out = Path::new(result["files"][0].as_str().unwrap());
        (picture(out), result["warnings"].clone())
    };
    let (baseline, _) = run(json!({"path": plain}), "plain", false);
    let (stored, warnings) = run(json!({"path": path}), "stored", false);
    assert_eq!((stored.1, stored.2), ((w / 2) as u32, (h / 2) as u32));
    assert!(stored.0 > baseline.0, "stored exposure brightens the crop");
    assert_eq!(warnings.as_array().unwrap().len(), 1, "{warnings}");
    assert!(warnings[0]["file"].as_str().unwrap().ends_with("lens.png"), "{warnings}");
    assert!(warnings[0]["warning"].as_str().unwrap().contains("VignetteAmount"), "{warnings}");
    let (null, null_warnings) = run(json!({"path": path, "settings": null}), "null", false);
    assert_eq!(null, stored);
    assert_eq!(null_warnings[0]["warning"], warnings[0]["warning"]);
    assert_eq!(run(json!({"path": path, "settings": {}}), "explicit", false), (baseline, json!([])));
    assert_eq!(run(json!({"path": path}), "ignored", true), (baseline, json!([])));
}

#[test]
fn a_taken_name_is_never_replaced_and_the_other_raws_are_still_written() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b] = raws(dir.path(), &["a.dng", "b.dng"]).try_into().unwrap();
    let taken = dir.path().join("a.jpg");
    std::fs::write(&taken, b"not ours").unwrap();
    let report = save(json!([{"path": a}, {"path": b}]), json!({"format": "jpeg"})).unwrap();
    assert_eq!(std::fs::read(&taken).unwrap(), b"not ours", "the file that was there is kept");
    assert_eq!(report["errors"], json!([]), "{report}");
    assert!(dir.path().join("a_1.jpg").is_file(), "the taken name is numbered: {report}");
    assert!(dir.path().join("b.jpg").is_file(), "Save in Same Location writes beside the original, and the other raw is written");
}

#[test]
fn resize_depth_and_the_extension_case_apply() {
    let dir = tempfile::tempdir().unwrap();
    let [a] = raws(dir.path(), &["a.dng"]).try_into().unwrap();
    let options = json!({"format": "png", "extension": "upper", "resize": true, "fit": "longSide", "side": 20, "depth": "bits16"});
    let report = save(json!([{"path": a}]), options).unwrap();
    let written = dir.path().join("a.PNG");
    assert!(report["files"][0].as_str().is_some_and(|file| file.ends_with("a.PNG")), "the extension takes the upper case: {report}");
    let (_, w, h) = picture(&written);
    assert!(w.max(h) == 20 && w > h, "the long side is fitted and the proportions kept: {w}x{h}");
    let bytes = std::fs::read(&written).unwrap();
    let doc = photocraft_io::import("a.png", &bytes).unwrap().document;
    assert_eq!(doc.depth, photocraft_color::SampleType::U16, "16 bits per channel");
}

#[test]
fn limit_file_size_writes_the_smallest_jpeg_and_says_the_limit_was_not_met() {
    let dir = tempfile::tempdir().unwrap();
    let [a] = raws(dir.path(), &["a.dng"]).try_into().unwrap();
    let report = save(json!([{"path": a}]), json!({"format": "jpeg", "quality": 12, "limitSize": true, "limitKb": 1})).unwrap();
    assert!(dir.path().join("a.jpg").is_file(), "{report}");
    assert_eq!(report["warnings"].as_array().map(Vec::len), Some(1), "the unmet limit is reported: {report}");
}

#[test]
fn what_photocraft_cant_honour_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let [a] = raws(dir.path(), &["a.dng"]).try_into().unwrap();
    let file = json!([{"path": a}]);
    for (files, options, why) in [
        (file.clone(), json!({"format": "dng"}), "a format without a writer"),
        (file.clone(), json!({"metadata": "copyrightOnly"}), "a metadata choice"),
        (file.clone(), json!({"removeLocation": true}), "Remove Location Info"),
        (file.clone(), json!({"qualty": 3}), "an unknown option"),
        (file.clone(), json!({"destination": "newLocation"}), "a new location without a folder"),
        (json!([{"path": a, "demosaic": "fast"}]), json!({}), "an unknown demosaic"),
        (json!([]), json!({}), "no raws"),
    ] {
        assert!(save(files, options).is_err(), "{why} is refused");
    }
    let written: Vec<_> = std::fs::read_dir(dir.path()).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
    assert_eq!(written.len(), 1, "nothing but the raw: {written:?}");
}

#[test]
fn stop_saving_ends_before_the_next_raw_and_still_reports() {
    let dir = tempfile::tempdir().unwrap();
    let paths = raws(dir.path(), &["a.dng", "b.dng"]);
    let inputs: Vec<RawSaveInput> = paths
        .iter()
        .map(|path| {
            RawSaveInput::new(super::file_name_of(&path.to_string_lossy()), Some(path.to_string_lossy().into_owned()), Default::default(), Default::default())
        })
        .collect();
    let ctx = JobCtx::new();
    ctx.cancel();
    let report = save_raw_images(crate::session().prefs(), &inputs, &Default::default(), &ctx);
    assert_eq!(report["stopped"], true);
    assert_eq!(report["files"], json!([]), "nothing is written after the stop");
}

#[test]
fn jpeg_size_search_stops_after_a_cancelled_encode() {
    use photocraft_codecs::{ChannelLayout, Format, Image, encode};

    let size = 128;
    let pixels = (0..size * size).map(|i| ((i * 31 + i / 7) % 251) as u8).collect();
    let image = Image::from_u8(size, size, ChannelLayout::Gray, pixels).unwrap();

    let stopped = JobCtx::new();
    stopped.cancel();
    let result = encode_jpeg_to_limit(12, 1, &stopped, |_| panic!("a cancelled search started an encode"));
    assert!(matches!(result, Err(crate::EngineError::Cancelled)));

    for limit_kb in [1, 64] {
        let ctx = JobCtx::new();
        let mut attempted = Vec::new();
        let result = encode_jpeg_to_limit(12, limit_kb, &ctx, |quality| {
            attempted.push(quality);
            let bytes = encode(&image, Format::Jpeg, &Default::default()).unwrap();
            // Exercise both a retry and a fitting result without needing a timing race.
            assert_eq!(bytes.len() as u64 > u64::from(limit_kb) * 1024, limit_kb == 1);
            ctx.cancel();
            Ok(bytes)
        });
        assert!(matches!(result, Err(crate::EngineError::Cancelled)));
        assert_eq!(attempted, [12], "nothing is encoded again after Stop Saving");
    }
}

#[test]
fn stop_saving_a_running_save_still_delivers_what_it_finished() {
    let dir = tempfile::tempdir().unwrap();
    let paths = raws(dir.path(), &["a.dng"]);
    let inputs: Vec<RawSaveInput> =
        paths.iter().map(|path| RawSaveInput::new("a.dng", Some(path.to_string_lossy().into_owned()), Default::default(), Default::default())).collect();
    let mut s = crate::session();
    let prefs = s.prefs().clone();
    // The worker waits for the cancel, so the stop lands while it runs.
    let work = move |ctx: &JobCtx| {
        let started = std::time::Instant::now();
        while !ctx.cancelled() && started.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        Ok(save_raw_images(&prefs, &inputs, &Default::default(), ctx))
    };
    let started = s.start_job(RAW_SAVE_IMAGES, json!({}), "Save Images", false, work, |_, report| Ok(report)).unwrap();
    let crate::jobs::Started::Job(id) = started else { panic!("a session with workers runs it as a job") };
    assert!(s.cancel_job(id), "Stop Saving is accepted while the worker runs");
    let started = std::time::Instant::now();
    let outcome = loop {
        if let Some(event) = s.poll_jobs().into_iter().find(|event| event.id == id) {
            break event.outcome;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(30), "the stopped save never ended");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    let crate::jobs::JobOutcome::Done(report) = outcome else { panic!("the stopped save ends with its report, not as a bare cancel: {outcome:?}") };
    assert_eq!(report["stopped"], true, "{report}");
    assert_eq!(report["cancelled"], true, "the report says the save was stopped: {report}");
}

#[cfg(unix)]
#[test]
fn same_location_reads_the_folder_by_the_hosts_path_rules() {
    assert_eq!(super::folder_of("/photos/weird\name.dng"), ("/photos".to_owned(), "photos".to_owned()), "a backslash is part of a Unix file name");
    assert_eq!(super::folder_of("/a.dng").0, "/", "a file at the root saves at the root");
}

#[cfg(unix)]
#[test]
fn same_location_writes_into_a_folder_whose_name_ends_in_a_backslash() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("set\\");
    std::fs::create_dir(&folder).unwrap();
    let [a] = raws(&folder, &["a.dng"]).try_into().unwrap();
    let report = save(json!([{"path": a}]), json!({"format": "png"})).unwrap();
    assert!(folder.join("a.png").is_file(), "the file is beside its original: {report}");
}

/// Save Images develops each raw in a scratch session of its own; a PSD it writes still follows the user's Disable
/// Compression of PSD and PSB Files (#25917).
#[test]
fn a_psd_follows_disable_compression_of_psd_and_psb_files() {
    let dir = tempfile::tempdir().unwrap();
    let [a] = raws(dir.path(), &["a.dng"]).try_into().unwrap();
    let mut s = crate::session();
    s.edit_prefs(|p| p.file_handling.disable_psd_compression = true);
    let report = s.execute(RAW_SAVE_IMAGES, json!({"files": [{"path": a}], "options": {"format": "psd"}})).unwrap();
    assert_eq!(report["errors"], json!([]), "{report}");
    let file = craft_psd::PsdFile::from_bytes(&std::fs::read(dir.path().join("a.psd")).unwrap()).unwrap();
    assert_eq!(file.image_data.compression, craft_psd::Compression::Raw, "the merged image is written raw");
}
