//! #28623: a curve saturation of 100 means no change, so it is not reported as unsupported.

use super::*;

#[test]
fn only_another_curve_saturation_is_named() {
    for (value, named) in [("100", false), ("+100.0", false), ("80", true), ("0", true)] {
        let xmp = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.00" crs:CurveRefineSaturation="{value}"/></rdf:RDF></x:xmpmeta>"#
        );
        let report = load(&mut CameraRaw::default(), xmp.as_bytes()).unwrap();
        assert_eq!(!report.ignored.is_empty(), named, "{value}: {:?}", report.ignored);
        assert_eq!(report.applied, 1, "{value}: the exposure is used");
    }
}
