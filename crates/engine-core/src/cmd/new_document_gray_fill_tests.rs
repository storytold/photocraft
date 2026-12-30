//! New Document's 8-bit Grayscale fills (#28328).
use crate::Session;
use crate::color_cmds::ColorExt;
use craft_cms::pipeline::Stage;
use craft_cms::profile::{Lut, LutKind};
use craft_cms::{Clut, Curve, Profile, ProfileClass};
use serde_json::json;

fn level(s: &Session) -> i32 {
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layers.len(), 1);
    let sample = doc.layers[0].surface().unwrap().pixel(0, 0);
    (sample[0] * 255.0).round() as i32
}

#[test]
fn toolbox_and_custom_colours_use_the_new_documents_gray_profile() {
    let mut s = crate::session();
    s.tools.background = [10.0 / 255.0, 200.0 / 255.0, 30.0 / 255.0, 1.0];
    for (fill, expected) in [("backgroundColor", 154), ("#0ac81e", 154), ("#3366cc", 82), ("white", 255), ("black", 0)] {
        for profile in [None, Some("dot-gain-20-compat")] {
            let mut params = json!({"width":2,"height":3,"mode":"gray","background":fill});
            if let Some(id) = profile {
                params["profile"] = json!(id);
            }
            s.execute("file.new", params).unwrap();
            let doc = &s.active().unwrap().doc;
            assert!(doc.is_background(doc.layers[0].id));
            let tolerance = i32::from(expected != 0 && expected != 255);
            assert!((level(&s) - expected).abs() <= tolerance, "{fill} with {profile:?} gave {}", level(&s));
        }
    }
}

#[test]
fn explicit_and_working_gray_match_converting_the_same_rgb_colour() {
    let mut s = crate::session();
    let gamma = "gray-gamma-2.2";
    s.execute("file.new", json!({"width":2,"height":2,"background":"#0ac81e"})).unwrap();
    s.execute("edit.convertToProfile", json!({"profile":gamma,"dither":false})).unwrap();
    let converted = level(&s);
    let mut params = json!({"width":2,"height":2,"mode":"gray","background":"#0ac81e","profile":gamma});
    s.execute("file.new", params.clone()).unwrap();
    assert_eq!(level(&s), converted);
    assert!(s.active().unwrap().doc.icc_profile.is_some());
    s.color_mut().settings.working_gray = gamma.into();
    params["profile"] = json!("working");
    s.execute("file.new", params).unwrap();
    assert_eq!(level(&s), converted);
}

#[test]
fn unmanaged_and_deeper_gray_keep_the_original_luma() {
    let mut s = crate::session();
    for depth in [8, 16, 32] {
        let profile = if depth == 8 { "none" } else { "gray-gamma-2.2" };
        s.execute("file.new", json!({"width":2,"height":2,"mode":"gray","background":"#3366cc","profile":profile,"depth":depth})).unwrap();
        let gray = photocraft_color::convert::rgb_to_gray([0.2, 0.4, 0.8]);
        assert_eq!(level(&s), (gray * 255.0).round() as i32);
    }
}

#[test]
fn a_denied_working_profile_leaves_a_floating_selection_in_place() {
    let mut s = crate::session();
    s.color_mut().settings.working_gray = "private-gray.icc".into();
    s.authorize = Some(|id, p| {
        if id == "edit.profileInfo" && p["profile"] == "private-gray.icc" {
            return Err(crate::EngineError::Other("profile denied".into()));
        }
        Ok(())
    });
    // A solid white Background needs no profile read.
    s.execute("file.new", json!({"width":16,"height":16,"mode":"gray"})).unwrap();
    s.execute("select.rect", json!({"x":0,"y":0,"width":4,"height":4})).unwrap();
    s.execute("select.float", json!({"dx":8})).unwrap();
    let original = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.entries();
    let result = s.execute("file.new", json!({"width":2,"height":2,"mode":"gray","background":"#3366cc"}));
    assert!(result.unwrap_err().to_string().contains("profile denied"));
    assert_eq!(s.documents().len(), 1);
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some());
    assert!(std::sync::Arc::ptr_eq(&st.doc, &original));
    assert_eq!(st.history.entries(), history);
}

fn deny_private_gray(s: &mut Session) {
    s.color_mut().settings.working_gray = "private-gray.icc".into();
    s.authorize = Some(|id, p| {
        if id == "edit.profileInfo" && p["profile"] == "private-gray.icc" {
            return Err(crate::EngineError::Other("profile denied".into()));
        }
        Ok(())
    });
}

#[test]
fn black_and_white_keep_their_levels_at_any_alpha_without_reading_the_profile() {
    let mut s = crate::session();
    deny_private_gray(&mut s);
    for (fill, expected) in [("#00000080", 0), ("#ffffff80", 255), ("#000000", 0), ("#ffffff", 255)] {
        s.execute("file.new", json!({"width":2,"height":2,"mode":"gray","background":fill})).unwrap();
        assert_eq!(level(&s), expected, "{fill}");
    }
}

/// A gray profile whose perceptual table is lighter than gamma 2.2 and whose colorimetric table is gamma 2.2, so
/// the rendering intent changes the level. As a v4 table profile, it also has a lifted perceptual black point for Black
/// Point Compensation to reach.
fn intent_sensitive_gray() -> Profile {
    let table = |gamma: f32| {
        // The PCS is XYZ, encoded with Y = 1 at about half of the table's range: take Y to the gray level.
        let curve = (0..1024).map(|i| (i as f32 / 1023.0 * 65535.0 / 32768.0).min(1.0).powf(gamma.recip())).collect();
        let y = Clut::sample(vec![2; 3], 1, |xyz, out| out[0] = xyz[1]).unwrap();
        let stages = vec![Stage::Curves(vec![Curve::Identity; 3]), Stage::Clut(y), Stage::Curves(vec![Curve::Table(curve)])];
        Some(Lut { kind: LutKind::Lut16, inputs: 3, outputs: 1, stages })
    };
    // The way back, gamma 2.2 to XYZ: the black point is only the perceptual one in a profile with such a table.
    let d50 = craft_cms::math::D50;
    let xyz = Clut::sample(vec![2], 3, |v, out| out.iter_mut().zip(d50).for_each(|(o, w)| *o = v[0] * (w * 32768.0 / 65535.0) as f32)).unwrap();
    let stages = vec![Stage::Curves(vec![Curve::Gamma(2.2)]), Stage::Clut(xyz), Stage::Curves(vec![Curve::Identity; 3])];
    let mut p = Profile::gray(d50, Curve::Gamma(2.2)).unwrap();
    p.class = ProfileClass::Output;
    p.a2b = [None, Some(Lut { kind: LutKind::Lut16, inputs: 1, outputs: 3, stages }), None];
    p.b2a = [table(1.8), table(2.2), None];
    p
}

#[test]
fn session_intent_and_black_point_setting_match_convert_to_profile() {
    let mut s = crate::session();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("intent-sensitive-gray.icc");
    std::fs::write(&path, intent_sensitive_gray().with_encoded_bytes().to_bytes().as_slice()).unwrap();
    let gray = path.to_str().unwrap();
    let mut levels = Vec::new();
    // A dark colour, where Black Point Compensation moves the level.
    for (intent, bpc) in [("perceptual", false), ("perceptual", true), ("relative", true)] {
        s.execute("edit.colorSettings", json!({"intent": intent, "bpc": bpc})).unwrap();
        s.execute("file.new", json!({"width":2,"height":2,"background":"#0a1e0a"})).unwrap();
        s.execute("edit.convertToProfile", json!({"profile":gray,"dither":false})).unwrap();
        let converted = level(&s);
        s.execute("file.new", json!({"width":2,"height":2,"mode":"gray","background":"#0a1e0a","profile":gray})).unwrap();
        assert_eq!(level(&s), converted, "{intent} bpc {bpc}");
        levels.push(converted);
    }
    // Each setting gives its own level, so ignoring either one would show above.
    assert!(levels[0] < levels[1] && levels[1] < levels[2], "{levels:?}");
}
