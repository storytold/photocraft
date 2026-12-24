//! Image > Mode > 8, 16 and 32 Bits/Channel convert each layer in one pass, on all cores: the same
//! pixels as mapping its tones and converting its depth one after the other, or no change at all.

use super::*;

const DEPTHS: [(&str, SampleType); 3] = [("image.mode.bits8", SampleType::U8), ("image.mode.bits16", SampleType::U16), ("image.mode.bits32", SampleType::F32)];

/// A picture over several tiles: a filled Background, a layer of noise with a mask, a shape in a
/// group and a saved channel. In 32 bits some samples lie outside 0 to 1.
fn picture(mode: &str, depth: u32, profile: Option<&craft_cms::Profile>) -> Session {
    let mut s = crate::session();
    // A working gray with a curve, for the narrowing of a linear gray picture.
    s.execute("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"})).unwrap();
    s.execute("file.new", json!({"width": 700, "height": 300, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("shape.create", json!({"kind": "ellipse", "rect": [30, 20, 400, 200], "fill": "#cc5533"})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.edit("setup", |doc, _| {
        let channels = doc.pixel_format().channels();
        let l = &mut doc.layers[1];
        let r = Rect::new(-40, 10, 500, 280);
        let surf = l.surface_mut().unwrap();
        let len = r.width() as usize * r.height() as usize * surf.channels();
        let noise = |i: usize| (i % 65_521 * 7919 % 65_536) as f32 / 65_535.0;
        let wide = depth == 32;
        surf.write_region(r, &(0..len).map(|i| if wide { noise(i) * 1.5 - 0.2 } else { noise(i) }).collect::<Vec<_>>());
        l.mask.as_mut().unwrap().surface.write_region(r, &(0..len / channels).map(noise).collect::<Vec<_>>());
        if let Some(p) = profile {
            doc.icc_profile = Some(p.to_bytes());
        }
        Ok(())
    })
    .unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Saved"})).unwrap();
    s
}

/// The conversion as it was: every layer's tones mapped at one depth, then every surface converted.
fn one_step_after_the_other(doc: &mut Document, depth: SampleType, working: &craft_cms::Profile) {
    let to_linear = depth == SampleType::F32;
    let (tone, _) = plan_depth_crossing(doc, doc.depth, depth, working);
    let mode = doc.mode;
    let convert = |doc: &mut Document| {
        for_each_surface(&mut doc.layers, true, &mut |surf, _| *surf = surf.convert(surf.format().with_sample(depth)));
        for ch in doc.channels.iter_mut() {
            ch.surface = ch.surface.convert(ch.surface.format().with_sample(depth));
        }
    };
    if to_linear {
        convert(doc);
    }
    for_each_surface(&mut doc.layers, false, &mut |surf, _| match &tone {
        DepthTone::None => {}
        DepthTone::DefaultTransfer(t) if to_linear => surf.map_color(|v| t.decode(v)),
        DepthTone::DefaultTransfer(t) => surf.map_color(|v| t.encode(v).clamp(0.0, 1.0)),
        DepthTone::DecodeCurve(c) => surf.map_color(|v| c.eval64(f64::from(v.max(0.0))) as f32),
        DepthTone::EncodeCurve(c) => surf.map_color(|v| c.eval_inverse(v.max(0.0)).clamp(0.0, 1.0)),
        DepthTone::Transform(t) => *surf = crate::color_cmds::convert_surface(surf, mode, surf.format(), t),
    });
    if !to_linear {
        convert(doc);
    }
}

fn surfaces(doc: &Document) -> Vec<Surface> {
    let mut out: Vec<Surface> = doc.channels.iter().map(|c| c.surface.clone()).collect();
    for_each_surface(&mut doc.layers.to_vec(), true, &mut |surf, _| out.push(surf.clone()));
    out
}

#[test]
fn every_change_of_depth_gives_the_pixels_of_the_separate_steps() {
    use craft_cms::Builtin;
    // Three different curves: no single one describes the profile, so its colours go through a transform.
    let mut uneven = Builtin::Srgb.profile().clone();
    if let Some([_, g, _]) = &mut uneven.trc {
        *g = craft_cms::Curve::Gamma(1.9);
    }
    let uneven = uneven.with_encoded_bytes();
    let mut linear = Builtin::AdobeRgbCompat.profile().clone();
    linear.trc = Some([craft_cms::Curve::Identity, craft_cms::Curve::Identity, craft_cms::Curve::Identity]);
    let linear = linear.with_encoded_bytes();
    let cases = [
        ("rgb", None),
        ("rgb", Some(Builtin::AdobeRgbCompat.profile())),
        ("rgb", Some(&uneven)),
        ("rgb", Some(&linear)),
        ("gray", None),
        ("gray", Some(Builtin::GrayGamma22.profile())),
        ("gray", Some(craft_cms::builtin::linear_gray())),
        ("cmyk", None),
        ("lab", None),
    ];
    let mut tones = std::collections::BTreeSet::new();
    for (mode, profile) in cases {
        for (bits, from) in [(8, SampleType::U8), (16, SampleType::U16), (32, SampleType::F32)] {
            if mode != "rgb" && mode != "gray" && bits == 32 {
                continue;
            }
            for (cmd, to) in DEPTHS {
                if from == to || !picture(mode, bits, profile).is_enabled(cmd) {
                    continue;
                }
                let mut s = picture(mode, bits, profile);
                let what = format!("{mode} {bits} bits, {:?}, {cmd}", profile.map(|p| &p.description));
                let working = crate::color_cmds::ColorExt::color(&s).working(s.active().unwrap().doc.mode);
                let mut want = (*s.active().unwrap().doc).clone();
                tones.insert(match plan_depth_crossing(&want, from, to, &working).0 {
                    DepthTone::None => "none",
                    DepthTone::DefaultTransfer(_) => "default",
                    DepthTone::DecodeCurve(_) => "decode",
                    DepthTone::EncodeCurve(_) => "encode",
                    DepthTone::Transform(_) => "transform",
                });
                one_step_after_the_other(&mut want, to, &working);
                s.execute(cmd, json!({})).unwrap();
                let (got, want) = (surfaces(&s.active().unwrap().doc), surfaces(&want));
                assert_eq!(got.len(), want.len());
                assert!(got.len() >= 5, "{what}: layers, mask, shape and channel");
                for (i, (got, want)) in got.iter().zip(&want).enumerate() {
                    assert_eq!(got.format(), want.format(), "{what}: surface {i}");
                    // Compares the stored bytes and which tiles are stored.
                    assert!(got == want, "{what}: surface {i}");
                }
            }
        }
    }
    assert_eq!(tones.into_iter().collect::<Vec<_>>(), ["decode", "default", "encode", "none", "transform"], "every way the tones can change is covered");
}

#[test]
fn a_refused_change_of_depth_leaves_the_document_and_history_alone() {
    for (bits, cmd) in [(8, "image.mode.bits32"), (32, "image.mode.bits8"), (8, "image.mode.bits16")] {
        let mut s = picture("rgb", bits, None);
        let before = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let mut refused = 0;
        loop {
            crate::allocation::fail_after_for_test(refused);
            let Err(e) = s.execute(cmd, json!({})) else { break };
            assert!(e.to_string().contains("not enough memory for changing the bit depth"), "{cmd}: {e}");
            let st = s.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&before.0, &st.doc) && before.1 == st.history.past_len(), "{cmd}: the document changed");
            refused += 1;
            assert!(refused < 50, "{cmd} never succeeds");
        }
        crate::allocation::fail_after_for_test(usize::MAX);
        assert!(refused >= 5, "{cmd} can fail at every layer, mask and channel, not only {refused} times");
        s.execute("edit.undo", json!({})).unwrap();
        assert!(s.active().unwrap().doc.layers == before.0.layers, "{cmd}: undo");
    }
}
