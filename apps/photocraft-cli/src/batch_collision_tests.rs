//! `batch` warns, before it processes anything, when two inputs get one output name: the later
//! result replaces the earlier one, as Photoshop's Batch does (docs/batch-naming.md), but no
//! longer silently (#17289).

use crate::test_support::{Invoke, invoke};

/// A folder `in` holding `names` as small images in the format each extension names, each a
/// different width, so a result shows which input it came from.
fn inputs(dir: &std::path::Path, names: &[&str]) {
    std::fs::create_dir_all(dir.join("in")).unwrap();
    std::fs::write(dir.join("actions.json"), "[]").unwrap();
    for (i, name) in names.iter().enumerate() {
        let width = 8 + i;
        let path = dir.join("in").join(name);
        let Invoke { code, stderr, .. } = invoke(&["run", "--new", &format!(r#"{{"width":{width},"height":6}}"#), "--out", path.to_str().unwrap()]);
        assert_eq!(code, 0, "{stderr}");
    }
}

fn batch(dir: &std::path::Path, extra: &[&str]) -> Invoke {
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let mut args = vec!["batch".to_owned(), "--actions".into(), path("actions.json"), "--in".into(), path("in"), "--out".into(), path("out")];
    args.extend(extra.iter().map(|s| (*s).to_owned()));
    invoke(&args.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Whether `dir` sees `A` and `a` as one name (macOS and Windows volumes usually do).
fn case_insensitive(dir: &std::path::Path) -> bool {
    let probe = dir.join("CaseProbe");
    std::fs::write(&probe, b"").unwrap();
    let insensitive = dir.join("caseprobe").exists();
    std::fs::remove_file(probe).unwrap();
    insensitive
}

/// The width of the image at `path`, which tells which input a result came from.
fn width(path: &std::path::Path) -> u64 {
    let Invoke { code, stdout, stderr } = invoke(&["info", path.to_str().unwrap(), "--compact"]);
    assert_eq!(code, 0, "{stderr}");
    serde_json::from_str::<serde_json::Value>(&stdout).unwrap()["width"].as_u64().unwrap()
}

fn shared_warnings(stderr: &str) -> Vec<&str> {
    stderr.lines().filter(|line| line.starts_with("warning:") && line.contains("are both saved as")).collect()
}

#[test]
fn two_inputs_saved_under_one_name_are_reported_before_processing() {
    let dir = tempfile::tempdir().unwrap();
    inputs(dir.path(), &["pic.png", "pic.tif"]);
    let Invoke { code, stdout, stderr } = batch(dir.path(), &["--format", "jpg"]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let warnings = shared_warnings(&stderr);
    assert_eq!(warnings.len(), 1, "{stderr}");
    let warning = warnings[0];
    assert!(warning.contains("pic.png") && warning.contains("pic.tif") && warning.contains("pic.jpg"), "names both inputs and the shared result: {warning}");
    assert!(warning.contains("--naming"), "says how to keep both: {warning}");
    assert!(stderr.find(warning).unwrap() < stderr.find("lossy").unwrap(), "warned before the first file is saved: {stderr}");
    assert_eq!(width(&dir.path().join("out/pic.jpg")), 9, "the later input's result, as Photoshop keeps it");
}

#[test]
fn a_naming_template_that_gives_inputs_one_name_is_reported_once_per_replaced_result() {
    let dir = tempfile::tempdir().unwrap();
    inputs(dir.path(), &["a.png", "b.png", "c.png"]);
    let Invoke { code, stdout, stderr } = batch(dir.path(), &["--naming", "result.{ext}"]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let warnings = shared_warnings(&stderr);
    assert_eq!(warnings.len(), 2, "{stderr}");
    assert!(warnings[0].contains("a.png and ") && warnings[0].contains("b.png are both"), "{stderr}");
    assert!(warnings[1].contains("b.png and ") && warnings[1].contains("c.png are both"), "{stderr}");
}

/// `Logo.png` and `logo.tif` saved as JPEG are one file where the disk ignores case, and two
/// where it doesn't: the warning follows the disk.
#[test]
fn names_that_differ_only_in_case_are_reported_only_where_the_disk_ignores_case() {
    let dir = tempfile::tempdir().unwrap();
    inputs(dir.path(), &["Logo.png", "logo.tif"]);
    let Invoke { code, stdout, stderr } = batch(dir.path(), &["--format", "jpg"]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let warnings = shared_warnings(&stderr);
    if case_insensitive(dir.path()) {
        assert_eq!(warnings.len(), 1, "{stderr}");
        assert!(warnings[0].contains("Logo.png") && warnings[0].contains("logo.tif"), "{stderr}");
    } else {
        assert!(warnings.is_empty(), "{stderr}");
        assert!(dir.path().join("out/Logo.jpg").is_file() && dir.path().join("out/logo.jpg").is_file());
    }
}

/// Distinct names give no warning: `--naming` with `{serial}` resolves the clash, and the default
/// names of a format-keeping run differ by extension.
#[test]
fn distinct_output_names_give_no_warning() {
    let dir = tempfile::tempdir().unwrap();
    inputs(dir.path(), &["pic.png", "pic.tif"]);
    let Invoke { code, stdout, stderr } = batch(dir.path(), &["--format", "jpg", "--naming", "{name}_{serial}.{ext}"]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.contains("2 succeeded, 0 failed") && shared_warnings(&stderr).is_empty(), "{stdout}{stderr}");
    let Invoke { code, stdout, stderr } = batch(dir.path(), &[]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(shared_warnings(&stderr).is_empty(), "{stderr}");
    assert!(dir.path().join("out/pic.png").is_file() && dir.path().join("out/pic.tif").is_file());
}
