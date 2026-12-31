//! #27521: repeat the constrained warp on the current layer, using the original settings.

use super::*;

const LAST: &str = "filter.lastFilter";

fn picture() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(8, 6, 48, 36)), "#e04400");
    s
}

fn settings() -> Value {
    json!({
        "model": "fisheye", "focalLength": 15, "cropFactor": 1.5, "scale": 90,
        "constraints": [{"a": [8, 10], "b": [55, 15], "orientation": "horizontal"}]
    })
}

fn pixels(s: &Session, id: LayerId) -> Surface {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().clone()
}

#[test]
fn repeat_warps_the_active_layer_like_a_direct_run() {
    for switch in [false, true] {
        let mut s = picture();
        if switch {
            s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        }
        let first = s.active().unwrap().active_layer.unwrap();
        let mut params = settings();
        params["layer"] = json!(first.0);
        s.execute(WIDE, params).unwrap();
        let original = pixels(&s, first);
        if switch {
            s.execute("layer.new.layer", json!({})).unwrap();
            crate::tests::fill_active(&mut s, Some(Rect::new(10, 8, 54, 25)), "#007766");
        }
        let target = s.active().unwrap().active_layer.unwrap();
        let before = pixels(&s, target);
        let steps = s.active().unwrap().history.past_len();
        assert!(s.is_enabled(LAST));
        s.execute(LAST, json!({})).unwrap();
        let after = pixels(&s, target);
        assert_ne!(after, before);
        if switch {
            assert_eq!(pixels(&s, first), original);
        }
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Adaptive Wide Angle"));
        assert!(s.undo());
        s.execute(WIDE, settings()).unwrap();
        assert_eq!(after, pixels(&s, target));
    }
}

#[test]
fn repeat_respects_the_mask_and_channel_refusal() {
    let mut s = picture();
    s.execute(WIDE, settings()).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.new", json!({"fill": "black"})).unwrap();
    for channel in [json!("mask"), json!(0)] {
        s.execute("channel.target", json!({"channel": channel})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        assert!(!s.is_enabled(LAST));
        assert_eq!(s.disabled_reason(LAST), s.disabled_reason(WIDE));
        assert!(s.execute(LAST, json!({})).is_err());
        assert_eq!(s.active().unwrap().doc, before);
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}

/// Neither the document nor its history changes when `id` is refused with `params`.
fn assert_refused(s: &mut Session, id: &str, params: Value) {
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute(id, params).is_err(), "{id}");
    assert_eq!(s.active().unwrap().doc, before, "{id}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "{id}");
}

#[test]
fn a_generative_layer_is_rasterized_before_the_warp_or_its_repeat() {
    let mut s = picture();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    s.execute(WIDE, settings()).unwrap();
    let plain = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(10, 8, 54, 25)), "#007766");
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("generative", |doc, _| {
        let layer = doc.layer_mut(id).unwrap();
        let shown = layer.surface().unwrap().clone();
        layer.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("a cloud", vec![shown])));
        Ok(())
    })
    .unwrap();
    for command in [WIDE, LAST] {
        assert_eq!(s.disabled_reason(command).as_deref(), Some(crate::generative_cmds::PAINT_REFUSAL), "{command}");
        assert_refused(&mut s, command, json!({}));
    }

    let generative = s.active().unwrap().doc.layer(id).unwrap().clone();
    for command in [WIDE, LAST] {
        let before = pixels(&s, plain);
        let mut params = if command == WIDE { settings() } else { json!({}) };
        params["layer"] = json!(plain.0);
        assert!(s.is_enabled_with(command, &params), "{command}");
        s.precheck(command, &params).unwrap();
        if command == LAST {
            params["rasterize"] = json!(true);
        }
        s.execute(command, params).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.active_layer, Some(id), "{command}");
        assert_eq!(st.doc.layer(id).unwrap(), &generative, "{command}");
        assert_ne!(pixels(&s, plain), before, "{command}");
    }

    s.execute("layer.select", json!({"layer": plain.0})).unwrap();
    s.execute("select.rect", json!({"x": 12, "y": 12, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 4, "dy": 2})).unwrap();
    for command in [WIDE, LAST] {
        let params = json!({"layer": id.0});
        assert_eq!(s.disabled_reason_with(command, &params).as_deref(), Some(crate::generative_cmds::PAINT_REFUSAL), "{command}");
        assert_refused(&mut s, command, params);
        let floating = crate::float_cmds::floating(s.active().unwrap()).unwrap();
        assert_eq!((floating.layer, floating.offset), (plain, (4, 2)), "{command}");
    }

    let before = pixels(&s, id);
    s.execute(LAST, json!({"layer": id.0, "rasterize": true})).unwrap();
    assert!(s.active().unwrap().doc.layer(id).unwrap().generative.is_none());
    assert_ne!(pixels(&s, id), before);
}

#[test]
fn a_repeat_keeps_the_focal_settings_in_another_document() {
    let source_exif = exif::build(&exif::CameraInfo { focal_length: Some(8.0), focal_length_35mm: Some(16.0), ..Default::default() });
    for source_exif in [Some(source_exif.into()), None, Some(vec![0].into())] {
        let mut s = picture();
        s.edit("source metadata", |doc, _| {
            doc.metadata.exif = source_exif;
            Ok(())
        })
        .unwrap();
        let mut params = settings();
        let fields = params.as_object_mut().unwrap();
        fields.remove("focalLength");
        fields.remove("cropFactor");
        let crate::jobs::Started::Job(job) = s.start(WIDE, params.clone()).unwrap() else { panic!("expected a filter job") };

        s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
        crate::tests::fill_active(&mut s, Some(Rect::new(8, 6, 48, 36)), "#e04400");
        s.edit("destination metadata", |doc, _| {
            doc.metadata.exif = Some(exif::build(&exif::CameraInfo { focal_length: Some(50.0), focal_length_35mm: Some(75.0), ..Default::default() }).into());
            Ok(())
        })
        .unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        let first = s.wait_job(job).unwrap();
        let repeated = s.execute(LAST, json!({})).unwrap();
        assert_eq!(repeated["params"]["focalLength"], first["params"]["focalLength"]);
        assert_eq!(repeated["params"]["cropFactor"], first["params"]["cropFactor"]);
        assert_eq!(repeated["focalPx"], first["focalPx"]);
        let repeated_pixels = pixels(&s, id);
        assert!(s.undo());
        s.execute(WIDE, params).unwrap();
        assert_ne!(pixels(&s, id), repeated_pixels);
    }
}

#[test]
fn a_repeat_replays_an_exif_focal_length_past_the_dialog_range() {
    for focal in [200.0, 300.0] {
        let mut s = picture();
        s.edit("source metadata", |doc, _| {
            doc.metadata.exif = Some(exif::build(&exif::CameraInfo { focal_length: Some(focal), ..Default::default() }).into());
            Ok(())
        })
        .unwrap();
        let mut params = settings();
        let fields = params.as_object_mut().unwrap();
        fields.remove("focalLength");
        fields.remove("cropFactor");
        let first = s.execute(WIDE, params.clone()).unwrap();
        assert_eq!(first["params"]["focalLength"], focal, "{first}");
        assert!(s.is_enabled(LAST));
        let repeated = s.execute(LAST, json!({})).unwrap_or_else(|e| panic!("{focal} mm: {e}"));
        assert_eq!(repeated["params"]["focalLength"], focal);
        assert_eq!(repeated["focalPx"], first["focalPx"]);
        // A call that names an out-of-range focal length is still refused.
        let mut typed = settings();
        typed["focalLength"] = json!(focal + 100.0);
        assert!(s.execute(WIDE, typed).is_err());
    }
}

#[test]
fn a_mask_target_named_in_the_call_greys_the_repeat() {
    let mut s = picture();
    s.execute(WIDE, settings()).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let params = json!({"target": "mask"});
    assert!(s.is_enabled(LAST));
    assert!(!s.is_enabled_with(LAST, &params));
    assert_eq!(s.disabled_reason_with(LAST, &params), s.disabled_reason_with(WIDE, &params));
    assert_refused(&mut s, LAST, params);
}

#[test]
fn the_empty_multichannel_background_refuses_the_repeat() {
    let mut s = picture();
    s.execute(WIDE, settings()).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.active().unwrap().doc.is_multichannel_inks_only());
    for command in [WIDE, LAST] {
        assert!(!s.is_enabled(command), "{command}");
        assert_refused(&mut s, command, json!({}));
    }
}

#[test]
fn a_repeat_is_its_own_step_after_a_run_with_a_history_key() {
    let mut s = picture();
    let id = s.active().unwrap().active_layer.unwrap();
    let mut params = settings();
    params["coalesce"] = json!("script");
    s.execute(WIDE, params).unwrap();
    let first = pixels(&s, id);
    s.execute(LAST, json!({})).unwrap();
    assert_ne!(pixels(&s, id), first);
    assert!(s.undo());
    assert_eq!(pixels(&s, id), first);
}
