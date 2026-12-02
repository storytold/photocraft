use super::*;
use crate::lens::{LensCorrection, LensMap, LensProfile};

fn xml(models: &str) -> String {
    format!(
        r#"<photoshop:CameraProfiles xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:c="http://ns.adobe.com/photoshop/1.0/camera-profile"><rdf:RDF><rdf:Description c:LensPrettyName="Synthetic" c:FocalLength="50">{models}</rdf:Description></rdf:RDF></photoshop:CameraProfiles>"#
    )
}

fn perspective(k: f64) -> String {
    format!(r#"<c:PerspectiveModel c:FocalLengthX="1" c:FocalLengthY="1" c:ImageXCenter="0.5" c:ImageYCenter="0.375" c:RadialDistortParam1="{k}"/>"#)
}

#[test]
fn parses_attributes_and_rdf_child_properties() {
    let input = xml(
        r#"<c:PerspectiveModel><rdf:Description><c:FocalLengthX>1.2</c:FocalLengthX><c:FocalLengthY>1.1</c:FocalLengthY><c:RadialDistortParam1>-0.2</c:RadialDistortParam1><c:RadialDistortParam2>0.01</c:RadialDistortParam2><c:RadialDistortParam3>0.001</c:RadialDistortParam3><c:TangentialDistortParam1>0.003</c:TangentialDistortParam1></rdf:Description></c:PerspectiveModel><c:VignetteModel c:FocalLengthX="1" c:FocalLengthY="1" c:VignetteModelParam1="-0.4"/><c:ChromaticRedGreenModel c:ScaleFactor="1.01"/><c:ChromaticBlueGreenModel c:ScaleFactor="0.99"/>"#,
    );
    let p = parse(input.as_bytes()).unwrap();
    assert_eq!(p.name, "Synthetic");
    assert_eq!(p.distortion.focal, [1.2, 1.1]);
    assert_eq!(p.distortion.radial, [-0.2, 0.01, 0.001]);
    assert_eq!(p.distortion.tangential, [0.003, 0.0]);
    assert_eq!(p.vignette.unwrap().radial, [-0.4, 0.0, 0.0]);
    assert_eq!(p.red.unwrap().scale, 1.01);
    assert_eq!(p.blue.unwrap().scale, 0.99);
}

#[test]
fn camera_coordinates_and_correction_switches() {
    let input = xml(&format!(
        r#"{}<c:VignetteModel c:FocalLengthX="1" c:FocalLengthY="1" c:ImageYCenter="0.375" c:VignetteModelParam1="-0.4"/><c:ChromaticRedGreenModel c:FocalLengthX="1" c:FocalLengthY="1" c:ImageYCenter="0.375" c:ScaleFactor="1.01"/>"#,
        perspective(-0.4)
    ));
    let p = parse(input.as_bytes()).unwrap();
    let frame = Rect::new(0, 0, 400, 300);
    let lc = LensCorrection { profile: Some(LensProfile { lcp: Some(p), ..Default::default() }), ..Default::default() };
    let s = LensMap::new(&lc, frame).sample(0.0, 0.0).unwrap();
    assert_eq!(s.p, [31.25, 23.4375]);
    assert!(s.pr[0] < s.p[0]);
    assert!(s.gain > 1.0);
    let lc = LensCorrection { correct_distortion: false, correct_ca: false, correct_vignette: false, ..lc };
    let s = LensMap::new(&lc, frame).sample(0.0, 0.0).unwrap();
    assert_eq!(s.p, [0.0, 0.0]);
    assert_eq!(s.pr, s.p);
    assert_eq!(s.gain, 1.0);
}

#[test]
fn rejects_malformed_hostile_and_ambiguous_profiles() {
    for input in [
        "<CameraProfiles><PerspectiveModel></CameraProfiles>".to_owned(),
        "<!DOCTYPE CameraProfiles [<!ENTITY x SYSTEM 'file:///private'>]><CameraProfiles>&x;</CameraProfiles>".to_owned(),
        xml(&perspective(f64::NAN)),
        xml(&perspective(f64::INFINITY)),
        xml(&perspective(1e50)),
        xml(&format!("{}{}", perspective(0.0), perspective(0.1))),
        xml(r#"<c:PerspectiveModel c:FocalLengthX="0"/>"#),
        xml("<c:FisheyeModel/>"),
        xml(&format!("{}{}{}", "<x>".repeat(35), perspective(0.0), "</x>".repeat(35))),
        " ".repeat(MAX_BYTES + 1),
    ] {
        assert!(parse(input.as_bytes()).is_err(), "accepted hostile LCP");
    }
}

#[test]
fn profile_correction_preserves_depth_and_edge_fill() {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_raster::Surface;
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let fmt = PixelFormat::new(ColorMode::Rgb, depth, true);
        let mut source = Surface::new(fmt);
        source.write_region(Rect::new(0, 0, 40, 30), &vec![1.0; 40 * 30 * 4]);
        let p = parse(xml(&perspective(0.5)).as_bytes()).unwrap();
        let lc = LensCorrection { profile: Some(LensProfile { lcp: Some(p), ..Default::default() }), ..Default::default() };
        let out = crate::lens::correct(&source, Rect::new(0, 0, 40, 30), &lc);
        assert_eq!(out.format(), fmt);
        assert_eq!(out.rgba(0, 0)[3], 0.0);
        assert_eq!(out.rgba(20, 15)[3], 1.0);
    }
}
