//! #28641: values of unsupported settings that change nothing are not reported, so a batch, which
//! refuses a photo with reported settings, develops it.

use super::*;

/// What loading a settings file with these `crs:` attributes reports.
fn load_attributes(attributes: &str) -> LoadReport {
    let xmp = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
        <rdf:Description xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.00" {attributes}/></rdf:RDF></x:xmpmeta>"#
    );
    load(&mut CameraRaw::default(), xmp.as_bytes()).unwrap()
}

#[test]
fn the_default_noise_and_glow_values_open_without_a_message() {
    let glow = r#"crs:Glow="0" crs:GlowRange="50" crs:GlowSpread="50""#;
    for attributes in [
        format!(r#"{glow} crs:ColorNoiseReductionSmoothness="50""#),
        r#"crs:ColorNoiseReduction="25" crs:ColorNoiseReductionSmoothness="50""#.into(),
        // Parts of a Glow that is off or absent and of a Color noise reduction that is off, in any order.
        r#"crs:GlowWarmth="+20" crs:GlowStyle="2" crs:GlowDirection="90" crs:GlowSoftness="70""#.into(),
        r#"crs:GlowRange="80" crs:Glow="0""#.into(),
        r#"crs:ColorNoiseReductionSmoothness="80" crs:ColorNoiseReduction="0""#.into(),
    ] {
        let report = load_attributes(&attributes);
        assert!(report.ignored.is_empty(), "{attributes}: {:?}", report.ignored);
        assert!(report.applied > 0, "{attributes}: the other settings are used");
    }
}

#[test]
fn values_that_would_change_the_picture_are_still_named() {
    for (attributes, named) in [
        (r#"crs:Glow="30" crs:GlowRange="50" crs:GlowSpread="80""#, &["Glow", "GlowRange", "GlowSpread"][..]),
        (r#"crs:GlowRange="80" crs:Glow="unreadable""#, &["Glow", "GlowRange"]),
        (r#"crs:Glow="0" crs:GlowUnknown="1""#, &["GlowUnknown"]),
        // A value that isn't a number is damage the file has, whatever is off.
        (r#"crs:Glow="0" crs:GlowRange="wide""#, &["GlowRange"]),
        (r#"crs:ColorNoiseReduction="0" crs:ColorNoiseReductionSmoothness="soft""#, &["ColorNoiseReductionSmoothness"]),
        (r#"crs:ColorNoiseReductionSmoothness="80" crs:ColorNoiseReduction="25""#, &["ColorNoiseReductionSmoothness"]),
        (r#"crs:ColorNoiseReductionSmoothness="0" crs:ColorNoiseReduction="25""#, &["ColorNoiseReductionSmoothness"]),
    ] {
        assert_eq!(load_attributes(attributes).ignored, named, "{attributes}");
    }
}
