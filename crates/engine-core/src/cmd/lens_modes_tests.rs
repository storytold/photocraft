//! Lens Correction is greyed and refused in 32-bit RGB, CMYK, Lab and Multichannel documents (#30206). RGB 8- and
//! 16-bit and Grayscale 8- and 16-bit keep it. 32-bit Grayscale and Duotone were not measured and keep today's
//! behaviour. Adaptive Wide Angle takes none of these mode refusals but the 32-bit one.

use photocraft_raster::from_rgba;
use serde_json::json;

use super::{LENS, WIDE};
use crate::{EngineError, Session};

/// A document of `mode` and `depth` with a pixel layer, a gradient on the left half, above its Background.
fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, y) in (0..40).flat_map(|y| (0..30).map(move |x| (x, y))) {
            let px = from_rgba(&surf.format(), [x as f32 / 30.0, y as f32 / 40.0, 0.5, 1.0]);
            surf.write_pixel(x, y, &px);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn multichannel() -> Session {
    let mut s = session("rgb", 8);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

fn state(s: &Session) -> (std::sync::Arc<photocraft_doc::Document>, usize) {
    (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len())
}

/// Runs the filter where it is off: the reason names the mode or depth, and the document and history stay.
fn assert_refused(s: &mut Session, case: &str, word: &str) {
    let before = state(s);
    assert!(!s.is_enabled(LENS), "{case}: the menu item is greyed");
    let error = s.execute(LENS, json!({"distortion": 40})).unwrap_err();
    assert!(matches!(&error, EngineError::Disabled(_, why) if why.contains(word)), "{case}: {error}");
    assert_eq!(state(s), before, "{case}: the document and its history stay");
}

#[test]
fn refused_modes_are_greyed_and_refused_with_a_reason() {
    assert_refused(&mut session("rgb", 32), "RGB 32-bit", "32-bit");
    assert_refused(&mut session("cmyk", 8), "CMYK 8-bit", "CMYK");
    assert_refused(&mut session("lab", 8), "Lab 8-bit", "Lab");
    assert_refused(&mut multichannel(), "Multichannel", "Multichannel");
}

#[test]
fn deeper_cmyk_and_lab_documents_are_refused_too() {
    assert_refused(&mut session("cmyk", 16), "CMYK 16-bit", "CMYK");
    assert_refused(&mut session("lab", 16), "Lab 16-bit", "Lab");
}

/// The menu offers to rasterize a type layer when the reason is the layer's kind. Here that would not help.
#[test]
fn a_type_layer_in_a_refused_mode_gets_the_mode_reason() {
    for (case, mut s, word) in
        [("RGB 32-bit", session("rgb", 32), "32-bit"), ("CMYK 8-bit", session("cmyk", 8), "CMYK"), ("Lab 8-bit", session("lab", 8), "Lab")]
    {
        s.execute("type.create", json!({"x": 10, "y": 20, "text": "Hi", "size": 12})).unwrap();
        assert_refused(&mut s, case, word);
    }
}

fn assert_runs(s: &mut Session, case: &str) {
    assert_eq!(s.disabled_reason(LENS), None, "{case}");
    let before = s.active().unwrap().doc.clone();
    s.execute(LENS, json!({"distortion": 40})).unwrap_or_else(|e| panic!("{case}: {e}"));
    assert_ne!(s.active().unwrap().doc, before, "{case}: the filter runs");
}

#[test]
fn measured_live_documents_keep_lens_correction_and_it_runs() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("gray", 8), ("gray", 16)] {
        assert_runs(&mut session(mode, depth), &format!("{mode} {depth}-bit"));
    }
}

/// Not measured in the reference application: today's behaviour is kept.
#[test]
fn unmeasured_documents_keep_their_behaviour() {
    assert_runs(&mut session("gray", 32), "Grayscale 32-bit");
    let mut s = session("rgb", 8);
    s.execute("image.mode.grayscale", json!({})).unwrap();
    s.execute("image.mode.duotone", json!({})).unwrap();
    assert_runs(&mut s, "Duotone");
}

#[test]
fn a_targeted_alpha_channel_still_greys_the_filter() {
    let mut s = session("rgb", 8);
    s.execute("channel.new", json!({})).unwrap();
    assert_eq!(s.disabled_reason(LENS).as_deref(), Some("not available while a mask or channel is targeted"));
}

#[test]
fn converting_a_32_bit_document_to_16_bit_brings_lens_correction_back() {
    let mut s = session("rgb", 32);
    assert!(!s.is_enabled(LENS));
    s.execute("image.mode.bits16", json!({})).unwrap();
    assert!(s.is_enabled(LENS));
}

#[test]
fn adaptive_wide_angle_is_not_changed() {
    for (case, s) in [("CMYK 8-bit", session("cmyk", 8)), ("Lab 8-bit", session("lab", 8)), ("Gray 32-bit", session("gray", 32))] {
        assert_eq!(s.disabled_reason(WIDE), None, "{case}");
    }
    // Not the mode: a converted document has only the empty Background, which no pixel edit takes.
    let s = multichannel();
    assert_eq!(s.disabled_reason(WIDE).as_deref(), crate::ink_background_refusal(&s), "Multichannel");
    assert!(!s.is_enabled(WIDE), "Multichannel");
    assert_eq!(session("rgb", 32).disabled_reason(WIDE).as_deref(), Some("not available in 32-bit documents"));
    assert_eq!(session("rgb", 8).disabled_reason(WIDE), None);
}

/// Not measured in the reference application: a Lens Correction smart filter that is already in such a document keeps
/// rendering, and an edit (`layer.smartFilter.setParams`) renders too. Multichannel is left out.
#[test]
fn an_existing_lens_correction_smart_filter_keeps_rendering_in_refused_modes() {
    use photocraft_doc::LayerContent;

    fn filters(s: &Session) -> usize {
        let st = s.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("smart object") };
        sm.smart_filters.len()
    }
    fn params(s: &Session) -> serde_json::Value {
        let st = s.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("smart object") };
        sm.smart_filters[0].params.clone()
    }
    fn rendered(s: &Session) -> photocraft_raster::Surface {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone()
    }
    /// The layer as it renders with its smart filter hidden.
    fn unfiltered(s: &mut Session) -> photocraft_raster::Surface {
        s.execute("layer.smartFilter.setVisible", json!({"visible": false})).unwrap();
        let surface = rendered(s);
        s.execute("layer.smartFilter.setVisible", json!({"visible": true})).unwrap();
        surface
    }
    let distortion = json!({"distortion": 60});
    let profile = json!({"profileXml": r#"<CameraProfiles><PerspectiveModel FocalLengthX="1" FocalLengthY="1" ImageXCenter="0.5" ImageYCenter="0.3333333333333333" RadialDistortParam1="0.5"/></CameraProfiles>"#});
    for (case, convert, settings) in [
        ("RGB 32-bit", "image.mode.bits32", &distortion),
        ("RGB 32-bit with a lens profile", "image.mode.bits32", &profile),
        ("CMYK", "image.mode.cmyk", &distortion),
        ("Lab", "image.mode.lab", &distortion),
    ] {
        // The filter is added where the command is live, then the document changes mode.
        let mut s = session("rgb", if convert == "image.mode.bits32" { 16 } else { 8 });
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute(LENS, settings.clone()).unwrap();
        assert_eq!(filters(&s), 1, "{case}");
        s.execute(convert, json!({})).unwrap();
        assert_eq!(filters(&s), 1, "{case}: the smart filter stays");

        let before = rendered(&s);
        let plain = unfiltered(&mut s);
        assert!(before != plain, "{case}: the layer still shows the filter");
        assert!(rendered(&s) != plain, "{case}: the filter renders again when it is shown again");

        // Editing the existing filter still works, and the layer renders with the new settings.
        s.execute("layer.smartFilter.setParams", json!({"params": {"distortion": -30}})).unwrap_or_else(|e| panic!("{case}: {e}"));
        assert_eq!(params(&s)["distortion"], json!(-30), "{case}");
        let edited = rendered(&s);
        assert!(edited != before && edited != plain, "{case}: the layer renders the edited filter");
    }
}
