//! Blending when a settings file names none (#28951).

use super::*;

/// Blending after loading a settings file with these `crs:` attributes over `current`.
fn blending(attributes: &str, current: f32) -> Result<f32, String> {
    let xmp = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:crs="{CRS_NS}" {attributes}/></rdf:RDF></x:xmpmeta>"#
    );
    let mut params = CameraRaw::default();
    params.grade_blending = current;
    load(&mut params, xmp.as_bytes())?;
    Ok(params.grade_blending)
}

#[test]
fn split_toning_alone_blends_fully() -> Result<(), String> {
    let split = r#"crs:SplitToningHighlightHue="30" crs:SplitToningHighlightSaturation="80""#;
    assert_eq!(blending(split, 50.0)?, 100.0);
    assert_eq!(blending(split, 20.0)?, 100.0);
    assert_eq!(blending(r#"crs:SplitToningBalance="+10""#, 50.0)?, 100.0);
    Ok(())
}

#[test]
fn color_grading_without_blending_means_the_default() -> Result<(), String> {
    let grade = r#"crs:SplitToningHighlightHue="30" crs:ColorGradeMidtoneHue="0""#;
    assert_eq!(blending(grade, 50.0)?, 50.0);
    assert_eq!(blending(grade, 80.0)?, 50.0);
    Ok(())
}

#[test]
fn a_named_blending_or_no_toning_is_left_alone() -> Result<(), String> {
    assert_eq!(blending(r#"crs:SplitToningHighlightHue="30" crs:ColorGradeBlending="70""#, 50.0)?, 70.0);
    assert_eq!(blending(r#"crs:Exposure2012="+1.00""#, 50.0)?, 50.0);
    assert_eq!(blending(r#"crs:Exposure2012="+1.00""#, 80.0)?, 80.0);
    Ok(())
}
