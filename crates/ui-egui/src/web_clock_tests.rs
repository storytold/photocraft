//! The web build has no `std` clock: `std::time::Instant::now` and `std::time::SystemTime::now` panic there with
//! "time not implemented on this platform" (#334, #16583). Code that runs in the browser reads `web_time` instead.

use std::path::Path;

/// Whether an attribute keeps the item under it out of the web build: test code, native-only code, or one platform.
fn keeps_out_of_web(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("#[cfg(")
        && (line.contains("not(target_arch = \"wasm32\")") || line.contains("target_os =") || (line.contains("test") && !line.contains("not(test)")))
}

/// The lines that read a `std` clock in code the web build can run, as `line: text`.
fn std_clock_reads(text: &str) -> Vec<String> {
    let mut kept = Vec::new();
    // While an item behind `keeps_out_of_web` is open: the brace depth it started at, and whether its body has opened.
    let mut skipping: Option<(i32, bool)> = None;
    let mut pending = false;
    let mut depth = 0i32;
    for (n, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if skipping.is_none() && keeps_out_of_web(code) {
            pending = true;
            continue;
        }
        if pending && !code.trim_start().starts_with("#[") && !code.trim().is_empty() {
            skipping = Some((depth, false));
            pending = false;
        }
        let opens = code.matches('{').count() as i32;
        let closes = code.matches('}').count() as i32;
        if let Some((at, opened)) = skipping.as_mut() {
            depth += opens - closes;
            *opened |= opens > 0;
            if (*opened && depth <= *at) || (!*opened && code.trim_end().ends_with(';')) {
                skipping = None;
            }
            continue;
        }
        depth += opens - closes;
        kept.push((n + 1, code));
    }
    let imports = |name: &str| kept.iter().any(|(_, c)| c.trim_start().starts_with("use std::time::") && c.contains(name));
    let (instant, system) = (imports("Instant"), imports("SystemTime"));
    kept.iter()
        .filter(|(_, c)| {
            c.contains("std::time::Instant::now")
                || c.contains("std::time::SystemTime::now")
                || (instant && c.contains("Instant::now"))
                || (system && c.contains("SystemTime::now"))
        })
        .map(|(n, c)| format!("{n}: {}", c.trim()))
        .collect()
}

fn is_test_file(rel: &str) -> bool {
    rel.ends_with("tests.rs") || rel.split('/').any(|part| part == "tests" || part.ends_with("_tests"))
}

fn visit(dir: &Path, root: &Path, found: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            visit(&path, root, found);
            continue;
        }
        let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        if rel.ends_with(".rs") && !is_test_file(&rel) {
            found.extend(std_clock_reads(&std::fs::read_to_string(&path).unwrap()).into_iter().map(|hit| format!("{rel}:{hit}")));
        }
    }
}

#[test]
fn code_the_web_build_runs_reads_no_std_clock() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    visit(&root, &root, &mut found);
    assert!(found.is_empty(), "read web_time's Instant or SystemTime here; std's panics on the web:\n{}", found.join("\n"));
}

#[test]
fn the_scan_finds_a_std_clock_and_skips_test_and_native_code() {
    let source = r#"
use std::time::Instant;
fn preview() {
    let started = Instant::now();
}
#[cfg(test)]
mod tests {
    fn wait() { let _ = std::time::Instant::now(); }
}
#[cfg(not(target_arch = "wasm32"))]
fn native() {
    let _ = std::time::SystemTime::now();
}
fn stamp() -> String {
    format!("{:?}", std::time::SystemTime::now())
}
"#;
    assert_eq!(std_clock_reads(source), ["4: let started = Instant::now();", "15: format!(\"{:?}\", std::time::SystemTime::now())"]);
    assert!(std_clock_reads("use web_time::Instant;\nfn f() { let _ = Instant::now(); }").is_empty());
}

#[test]
fn a_remembered_gpu_failure_is_stamped_with_the_current_time() {
    let stamp = crate::gpu_memo::timestamp_now();
    let when = chrono::DateTime::parse_from_rfc3339(&stamp).unwrap_or_else(|e| panic!("{stamp}: {e}"));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    assert!((now - when.timestamp()).abs() <= 60, "{stamp} is not the current time");
}
