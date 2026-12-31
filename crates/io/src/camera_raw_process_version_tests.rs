//! #28632: a settings file made for an older `ProcessVersion` still loads its usable settings,
//! reports the older version without adding `ProcessVersion` to `ignored`, and leaves current or
//! unversioned files quiet.

use super::*;

fn xmp_with(body: &str) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:crs="{CRS_NS}" {body}/></rdf:RDF></x:xmpmeta>"#
    )
}

#[test]
fn older_process_versions_still_load_settings_and_report_version() -> Result<(), String> {
    for version in ["5.0", "5.7", "6.7", "10.0", "11.0", "15.3", "6"] {
        let xmp = xmp_with(&format!(r#"crs:ProcessVersion="{version}" crs:Exposure2012="+0.50" crs:Contrast2012="-15""#));
        let mut params = CameraRaw::default();
        let report = load(&mut params, xmp.as_bytes())?;
        assert_eq!(params.exposure, 0.5, "{version}: exposure should still apply");
        assert_eq!(params.contrast, -15.0, "{version}: contrast should still apply");
        assert_eq!(report.applied, 2, "{version}: supported settings count");
        assert_eq!(report.older_process_version.as_deref(), Some(version), "{version}: should report older version");
        assert!(report.ignored.is_empty(), "{version}: ProcessVersion must not enter ignored (Batch would refuse): {:?}", report.ignored);
    }
    Ok(())
}

#[test]
fn current_newer_and_missing_process_version_do_not_warn() -> Result<(), String> {
    for attrs in [
        r#"crs:ProcessVersion="15.4" crs:Exposure2012="+0.25""#,
        r#"crs:ProcessVersion=" 15.4 " crs:Exposure2012="+0.25""#,
        r#"crs:ProcessVersion="15.4.0" crs:Exposure2012="+0.25""#,
        r#"crs:ProcessVersion="15.5" crs:Exposure2012="+0.25""#,
        r#"crs:ProcessVersion="15.10" crs:Exposure2012="+0.25""#,
        r#"crs:ProcessVersion="16.0" crs:Exposure2012="+0.25""#,
        r#"crs:Exposure2012="+0.25""#,
    ] {
        let mut params = CameraRaw::default();
        let report = load(&mut params, xmp_with(attrs).as_bytes())?;
        assert_eq!(params.exposure, 0.25, "{attrs}");
        assert_eq!(report.older_process_version, None, "{attrs}: must not report older version");
        assert!(report.ignored.is_empty(), "{attrs}: {:?}", report.ignored);
    }
    let saved = save(&CameraRaw::default());
    let report = load(&mut CameraRaw::default(), saved.as_bytes())?;
    assert_eq!(report.older_process_version, None, "PhotoCraft's own saved settings use the current version");
    Ok(())
}

#[test]
fn element_form_and_unreadable_process_versions_do_not_panic() -> Result<(), String> {
    let element_xmp = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.00">
<crs:ProcessVersion>6.7</crs:ProcessVersion>
</rdf:Description></rdf:RDF></x:xmpmeta>"#
    );
    let mut params = CameraRaw::default();
    let report = load(&mut params, element_xmp.as_bytes())?;
    assert_eq!(params.exposure, 1.0);
    assert_eq!(report.older_process_version.as_deref(), Some("6.7"));
    assert!(report.ignored.is_empty());

    let oversized_patch = format!("6.7.{}", "9".repeat(64));
    let huge_patch = format!("6.7.{}", "0".repeat(4096));
    let leading_zeros_major = format!("{}6.7", "0".repeat(40));
    let leading_zeros_minor = format!("6.{}7", "0".repeat(40));
    for bad in [
        "",
        "   ",
        "abc",
        "-1.0",
        "15.4.0.1",
        "99999999999999999999.0",
        oversized_patch.as_str(),
        huge_patch.as_str(),
        leading_zeros_major.as_str(),
        leading_zeros_minor.as_str(),
    ] {
        let xmp = xmp_with(&format!(r#"crs:ProcessVersion="{bad}" crs:Exposure2012="+0.50""#));
        let mut params = CameraRaw::default();
        let report = load(&mut params, xmp.as_bytes())?;
        assert_eq!(params.exposure, 0.5, "{bad:?}");
        assert_eq!(report.older_process_version, None, "{bad:?}");
        assert!(report.ignored.is_empty(), "{bad:?}: {:?}", report.ignored);
    }
    Ok(())
}
