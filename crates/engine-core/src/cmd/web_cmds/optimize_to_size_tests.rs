//! #26517: Optimize to File Size. From the current settings it lowers Colors (GIF, PNG-8) or Quality (JPEG) until the
//! file is at most the Desired File Size or the format's minimum is reached, never with an error; headless through
//! Save for Web's `targetK`. The user's own presets are kept in the preferences.

use photocraft_doc::Layer;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// A 64×64 document of two crossing gradients with a little deterministic noise: many colours, so fewer colours
/// and a lower quality make a smaller file.
fn photo() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "name": "photo"})).unwrap();
    s.edit("paint", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster("Photo", fmt);
        let surf = l.surface_mut().unwrap();
        let mut seed = 0x2545_f491_u32;
        for y in 0..64 {
            for x in 0..64 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let noise = ((seed >> 16) & 0xff) as f32 / 255.0 * 0.2;
                let rgba = [x as f32 / 63.0, y as f32 / 63.0, (1.0 - x as f32 / 63.0 + noise).min(1.0), 1.0];
                surf.fill_rect(Rect::new(x, y, x + 1, y + 1), &photocraft_raster::from_rgba(&fmt, rgba));
            }
        }
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(())
    })
    .unwrap();
    s
}

/// Save for Web's estimate (no path) with `p`.
fn estimate(s: &mut Session, p: Value) -> Value {
    s.execute("file.export.saveForWebLegacy", p).unwrap()
}

fn bytes(r: &Value) -> u64 {
    r["bytes"].as_u64().expect("an estimate has its size")
}

#[test]
fn gif_128_dithered_below_its_size_ends_with_fewer_colours_and_a_smaller_file() {
    let mut s = photo();
    let full = estimate(&mut s, json!({"preset": "GIF 128 Dithered"}));
    let target = bytes(&full) * 3 / 4;
    let r = estimate(&mut s, json!({"preset": "GIF 128 Dithered", "targetK": target as f64 / 1024.0}));
    assert!(r["settings"]["colors"].as_u64().unwrap() < 128, "{r}");
    assert!(bytes(&r) <= bytes(&full), "{r}");
    assert_eq!(r["targetBytes"], json!(target), "{r}");
    if r["achieved"] == json!(true) {
        assert!(bytes(&r) <= target, "{r}");
    }
    // The settings found export to the size the search reported.
    let again = estimate(&mut s, r["settings"].clone());
    assert_eq!(bytes(&again), bytes(&r));
}

#[test]
fn size_search_keeps_the_highest_quality_that_fits() {
    let settings = crate::web_cmds::preset_settings("JPEG High").unwrap();
    assert!(settings.quality > 37);
    let found = crate::web_cmds::optimize_to_size(&settings, 375, |s| Ok(usize::from(s.quality) * 10)).unwrap();
    assert!(found.achieved);
    assert_eq!((found.settings.quality, found.bytes), (37, 370));
}

#[test]
fn zero_k_ends_at_the_minimum_without_an_error() {
    let mut s = photo();
    let r = estimate(&mut s, json!({"preset": "GIF 128 Dithered", "targetK": 0}));
    assert_eq!(r["achieved"], json!(false), "{r}");
    // The fewest colours the command takes (`colors` is 2..256).
    let fewest = estimate(&mut s, json!({"preset": "GIF 128 Dithered", "colors": 1}));
    assert_eq!(r["settings"]["colors"], fewest["colors"], "{r}");
    assert_eq!(bytes(&r), bytes(&fewest), "{r}");
}

#[test]
fn jpeg_at_a_target_lowers_quality() {
    let mut s = photo();
    let full = estimate(&mut s, json!({"preset": "JPEG High"}));
    let r = estimate(&mut s, json!({"preset": "JPEG High", "targetK": (bytes(&full) - 1) as f64 / 1024.0}));
    let start = u64::from(crate::web_cmds::preset_settings("JPEG High").unwrap().quality);
    assert!(r["settings"]["quality"].as_u64().unwrap() < start, "{r}");
    assert!(bytes(&r) < bytes(&full), "{r}");
    assert_eq!(r["settings"]["format"], json!("jpeg"), "{r}");
}

#[test]
fn fractional_percentages_survive_a_settings_round_trip() {
    let settings = crate::web_cmds::WebSettings::from_params(&json!({"webSnap": 5.4, "ditherAmount": 37.25}), "test").unwrap();
    let replay = crate::web_cmds::WebSettings::from_params(&settings.to_params(), "test").unwrap();
    assert_eq!(replay, settings);
}

#[test]
fn target_size_checks_the_rounded_byte_count() {
    let parse = |k: f64| super::super::settings::target_bytes(&json!({"targetK": k}), "test");
    let limit = (1u64 << 54) as f64;
    assert_eq!(parse(0.5 / 1024.0).unwrap(), Some(1));
    assert_eq!(parse(limit - 2.0).unwrap(), Some(u64::MAX - 2047));
    assert!(parse(limit).is_err());
    assert!(parse(f64::MAX).is_err());
}

#[test]
fn settings_that_already_fit_are_kept() {
    let mut s = photo();
    let full = estimate(&mut s, json!({"preset": "GIF 128 Dithered"}));
    let r = estimate(&mut s, json!({"preset": "GIF 128 Dithered", "targetK": (bytes(&full) + 1024) as f64 / 1024.0}));
    assert_eq!(r["achieved"], json!(true), "{r}");
    assert_eq!(r["settings"]["colors"], json!(128), "{r}");
    assert_eq!(bytes(&r), bytes(&full));
}

#[test]
fn a_target_with_a_file_to_write_is_refused_and_writes_nothing() {
    let mut s = photo();
    let path = std::env::temp_dir().join(format!("photocraft-optimize-size-{}.gif", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let r = s.execute("file.export.saveForWebLegacy", json!({"preset": "GIF 128 Dithered", "targetK": 1, "path": path.to_string_lossy()}));
    assert!(r.is_err(), "{r:?}");
    assert!(!path.exists());
    assert!(s.execute("file.export.saveForWebLegacy", json!({"targetK": -1})).is_err(), "a negative size is refused");
}

#[test]
fn the_users_presets_are_kept_renamed_and_deleted() {
    let mut s = crate::session();
    let names = |s: &Session| crate::web_cmds::user_presets(s.prefs()).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    s.prefs.edit(|p| {
        crate::web_cmds::save_user_preset(p, "Small GIF", json!({"format": "gif", "colors": 16}));
        crate::web_cmds::save_user_preset(p, "Photo", json!({"format": "jpeg", "quality": 40}));
    });
    assert_eq!(names(&s), ["Small GIF", "Photo"]);
    let kept = crate::web_cmds::user_presets(s.prefs());
    assert_eq!(kept[0].1["colors"], json!(16));
    s.prefs.edit(|p| crate::web_cmds::save_user_preset(p, "small gif", json!({"format": "gif", "colors": 8})));
    assert_eq!(names(&s), ["Photo", "small gif"], "saving under a taken name replaces that preset");
    s.prefs.edit(|p| crate::web_cmds::rename_user_preset(p, "Photo", "Portrait"));
    assert_eq!(names(&s), ["Portrait", "small gif"]);
    s.prefs.edit(|p| crate::web_cmds::delete_user_preset(p, "Portrait"));
    assert_eq!(names(&s), ["small gif"]);
}
